//! Experiment runs: reads the run sources listed in `config.runs`, links runs to components
//! and serves their metrics as columnar series.
//!
//! Supported formats: `pviz-jsonl` (`<path>/<run_id>/meta.json` + `metrics.jsonl`, one JSON
//! object per line). Other adapters (W&B, CSV...) will plug into [`discover`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use globset::GlobBuilder;
use serde::Serialize;
use serde_json::Value;

use crate::model::{Architecture, Config};

pub const DEFAULT_MAX_POINTS: usize = 2000;
const META_FILE: &str = "meta.json";
const METRICS_FILE: &str = "metrics.jsonl";
/// Keys of a metrics line that are not metrics.
const STEP_KEYS: [&str; 2] = ["step", "_step"];
const TS_KEYS: [&str; 2] = ["ts", "_timestamp"];

/// One run, without its metric history.
#[derive(Debug, Clone, Serialize)]
pub struct RunSummary {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Adapter that read it (`pviz-jsonl`, ...).
    pub format: String,
    /// Folder of the run, relative to the project root when inside it.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experiment: Option<String>,
    /// As written by the run (`running`, `finished`, `failed`...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// Last change of the metrics file (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub config: Value,
    /// Metric keys, sorted.
    pub metrics: Vec<String>,
    /// Number of logged steps.
    pub rows: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_step: Option<f64>,
    /// Last logged value of every metric.
    pub last: BTreeMap<String, f64>,
    /// Components this run belongs to (`runs` glob or `experiment` = component id).
    pub components: Vec<String>,
    #[serde(skip)]
    metrics_file: PathBuf,
}

/// Metric history in columns: row `i` is (`step[i]`, `ts[i]`, `metrics[k][i]`...).
/// Missing and non-finite values are `null`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Series {
    pub step: Vec<f64>,
    pub ts: Vec<Option<f64>>,
    pub metrics: BTreeMap<String, Vec<Option<f64>>>,
}

impl Series {
    fn len(&self) -> usize {
        self.step.len()
    }

    /// Adds a logged line. A line with the same step as the previous one is merged into it
    /// (metrics logged separately for the same step).
    fn push(&mut self, step: Option<f64>, ts: Option<f64>, values: Vec<(String, Option<f64>)>) {
        let step = step.unwrap_or(self.len() as f64);
        let merge = self.step.last() == Some(&step);
        if !merge {
            self.step.push(step);
            self.ts.push(ts);
            for col in self.metrics.values_mut() {
                col.push(None);
            }
        } else if ts.is_some() {
            *self.ts.last_mut().unwrap() = ts;
        }
        let n = self.len();
        for (key, value) in values {
            let col = self.metrics.entry(key).or_insert_with(|| vec![None; n]);
            if value.is_some() {
                col[n - 1] = value;
            }
        }
    }

    fn last_values(&self) -> BTreeMap<String, f64> {
        self.metrics
            .iter()
            .filter_map(|(k, col)| col.iter().rev().find_map(|v| *v).map(|v| (k.clone(), v)))
            .collect()
    }
}

/// Statistics of one metric (for agents).
#[derive(Debug, Clone, Serialize)]
pub struct MetricStats {
    pub count: usize,
    pub last: f64,
    pub last_step: f64,
    pub min: f64,
    pub min_step: f64,
    pub max: f64,
    pub max_step: f64,
}

pub fn stats(series: &Series) -> BTreeMap<String, MetricStats> {
    let mut out = BTreeMap::new();
    for (key, col) in &series.metrics {
        let mut s: Option<MetricStats> = None;
        for (i, v) in col.iter().enumerate() {
            let Some(v) = *v else { continue };
            let step = series.step[i];
            let st = s.get_or_insert(MetricStats {
                count: 0,
                last: v,
                last_step: step,
                min: v,
                min_step: step,
                max: v,
                max_step: step,
            });
            st.count += 1;
            st.last = v;
            st.last_step = step;
            if v < st.min {
                st.min = v;
                st.min_step = step;
            }
            if v > st.max {
                st.max = v;
                st.max_step = step;
            }
        }
        if let Some(s) = s {
            out.insert(key.clone(), s);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// incremental reading
// ---------------------------------------------------------------------------

/// Metric files read so far. A file is re-read only from where the last read stopped,
/// so polling a growing run costs only its new lines.
#[derive(Default)]
pub struct Cache {
    files: HashMap<PathBuf, Tail>,
}

#[derive(Default)]
struct Tail {
    /// Bytes consumed (always at the end of a complete line).
    offset: u64,
    series: Series,
    modified: Option<std::time::SystemTime>,
}

impl Cache {
    /// The series of a metrics file, reading what was appended since the last call.
    pub fn series(&mut self, file: &Path) -> &Series {
        let tail = self.files.entry(file.to_path_buf()).or_default();
        if let Err(e) = read_tail(file, tail) {
            tracing::debug!("reading {}: {e}", file.display());
        }
        &tail.series
    }

    /// Forgets files of runs that no longer exist.
    fn retain(&mut self, live: &HashSet<PathBuf>) {
        self.files.retain(|p, _| live.contains(p));
    }
}

fn read_tail(file: &Path, tail: &mut Tail) -> std::io::Result<()> {
    let meta = match fs::metadata(file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            *tail = Tail::default();
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let modified = meta.modified().ok();
    // Truncated or rewritten (same size or smaller but newer): start over.
    if meta.len() < tail.offset || (meta.len() == tail.offset && modified != tail.modified && tail.offset > 0) {
        *tail = Tail::default();
    }
    tail.modified = modified;
    if meta.len() == tail.offset {
        return Ok(());
    }
    let mut f = fs::File::open(file)?;
    f.seek(SeekFrom::Start(tail.offset))?;
    let mut buf = Vec::with_capacity((meta.len() - tail.offset) as usize);
    f.read_to_end(&mut buf)?;
    // Only complete lines: the last one may still be being written.
    let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
        return Ok(());
    };
    for line in buf[..end].split(|&b| b == b'\n') {
        parse_line(line, &mut tail.series);
    }
    tail.offset += end as u64 + 1;
    Ok(())
}

fn parse_line(line: &[u8], series: &mut Series) {
    let line = String::from_utf8_lossy(line);
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let obj = match serde_json::from_str::<Value>(line) {
        Ok(v) => v,
        // Python's json.dumps writes NaN / Infinity, which are not JSON.
        Err(_) => match serde_json::from_str::<Value>(
            &line.replace("-Infinity", "null").replace("Infinity", "null").replace("NaN", "null"),
        ) {
            Ok(v) => v,
            Err(_) => return,
        },
    };
    let Value::Object(map) = obj else { return };
    let num = |keys: &[&str]| keys.iter().find_map(|k| map.get(*k).and_then(Value::as_f64));
    let step = num(&STEP_KEYS);
    let ts = num(&TS_KEYS);
    let mut values = Vec::new();
    for (k, v) in &map {
        if STEP_KEYS.contains(&k.as_str()) || TS_KEYS.contains(&k.as_str()) {
            continue;
        }
        flatten(k, v, &mut values);
    }
    series.push(step, ts, values);
}

/// Numbers become metrics; nested objects become `parent/child` keys; other values are
/// ignored (`null` is kept as a missing value).
fn flatten(key: &str, v: &Value, out: &mut Vec<(String, Option<f64>)>) {
    match v {
        Value::Number(n) => out.push((key.to_string(), n.as_f64().filter(|f| f.is_finite()))),
        Value::Bool(b) => out.push((key.to_string(), Some(if *b { 1.0 } else { 0.0 }))),
        Value::Null => out.push((key.to_string(), None)),
        Value::Object(m) => {
            for (k, v) in m {
                flatten(&format!("{key}/{k}"), v, out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// discovery
// ---------------------------------------------------------------------------

pub struct RunList {
    pub runs: Vec<RunSummary>,
    /// Problems with the run sources (unknown format, missing folder...).
    pub warnings: Vec<String>,
}

/// All runs of the configured sources, with their summaries, linked to the components of
/// `arch`.
pub fn discover(root: &Path, config: Option<&Config>, arch: &Architecture, cache: &mut Cache) -> RunList {
    let mut runs: Vec<RunSummary> = Vec::new();
    let mut warnings = Vec::new();
    let sources = config.map(|c| c.runs.as_slice()).unwrap_or_default();
    for source in sources {
        match source.format.as_str() {
            "pviz-jsonl" => {
                let path = source.options.get("path").and_then(Value::as_str).unwrap_or("runs");
                let dir = root.join(path);
                if !dir.is_dir() {
                    warnings.push(format!("runs folder '{path}' (pviz-jsonl) does not exist yet"));
                    continue;
                }
                read_jsonl_dir(root, &dir, &mut runs);
            }
            other => warnings.push(format!("run format '{other}' is not supported yet")),
        }
    }

    // Same id from two sources: keep the first.
    let mut seen = HashSet::new();
    runs.retain(|r| {
        let fresh = seen.insert(r.id.clone());
        if !fresh {
            warnings.push(format!("run id '{}' appears twice: {} ignored", r.id, r.path));
        }
        fresh
    });

    let live: HashSet<PathBuf> = runs.iter().map(|r| r.metrics_file.clone()).collect();
    cache.retain(&live);
    for run in &mut runs {
        let series = cache.series(&run.metrics_file);
        run.metrics = series.metrics.keys().cloned().collect();
        run.rows = series.len();
        run.last_step = series.step.last().copied();
        run.last = series.last_values();
        run.components = linked_components(arch, run);
    }
    RunList { runs, warnings }
}

fn read_jsonl_dir(root: &Path, dir: &Path, out: &mut Vec<RunSummary>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for run_dir in dirs {
        let meta_path = run_dir.join(META_FILE);
        let metrics_file = run_dir.join(METRICS_FILE);
        if !meta_path.is_file() && !metrics_file.is_file() {
            continue;
        }
        let meta: Value = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let text = |k: &str| meta.get(k).and_then(Value::as_str).map(str::to_string);
        let id = run_dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let updated = fs::metadata(&metrics_file)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
        out.push(RunSummary {
            name: text("name").filter(|n| *n != id),
            id,
            format: "pviz-jsonl".into(),
            path: rel_path(root, &run_dir),
            experiment: text("experiment"),
            status: text("status"),
            started: text("started"),
            updated,
            config: meta.get("config").cloned().unwrap_or(Value::Null),
            metrics: Vec::new(),
            rows: 0,
            last_step: None,
            last: BTreeMap::new(),
            components: Vec::new(),
            metrics_file,
        });
    }
}

fn rel_path(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Components whose `runs` glob matches the run id or folder, or whose id is the run's
/// `experiment`.
fn linked_components(arch: &Architecture, run: &RunSummary) -> Vec<String> {
    arch.components
        .iter()
        .filter(|c| {
            run.experiment.as_deref() == Some(c.id.as_str())
                || c.runs.as_deref().is_some_and(|pattern| {
                    let pattern = pattern.trim_end_matches('/');
                    GlobBuilder::new(pattern)
                        .literal_separator(true)
                        .build()
                        .map(|g| {
                            let m = g.compile_matcher();
                            m.is_match(&run.id) || m.is_match(&run.path)
                        })
                        .unwrap_or(false)
                })
        })
        .map(|c| c.id.clone())
        .collect()
}

/// The full series of a run (`None` if no run has this id).
pub fn series(
    root: &Path,
    config: Option<&Config>,
    arch: &Architecture,
    cache: &mut Cache,
    id: &str,
) -> Option<(RunSummary, Series)> {
    let list = discover(root, config, arch, cache);
    let run = list.runs.into_iter().find(|r| r.id == id)?;
    let series = cache.series(&run.metrics_file).clone();
    Some((run, series))
}

// ---------------------------------------------------------------------------
// downsampling
// ---------------------------------------------------------------------------

/// Keeps only `keys` (all metrics if empty) and at most about `max_points` points per
/// metric: the rows are split in buckets and, for each metric, the min and max of every
/// bucket are kept (so spikes survive), plus the first and last point.
pub fn downsample(series: &Series, keys: &[String], max_points: usize) -> Series {
    let keys: Vec<&String> = if keys.is_empty() {
        series.metrics.keys().collect()
    } else {
        keys.iter().filter(|k| series.metrics.contains_key(*k)).collect()
    };
    let max_points = max_points.max(4);
    let mut keep: Vec<usize> = Vec::new();
    for key in &keys {
        let col = &series.metrics[*key];
        let rows: Vec<usize> = (0..col.len()).filter(|&i| col[i].is_some()).collect();
        if rows.len() <= max_points {
            keep.extend(&rows);
            continue;
        }
        let buckets = max_points / 2;
        let size = rows.len().div_ceil(buckets);
        for chunk in rows.chunks(size) {
            let (mut lo, mut hi) = (chunk[0], chunk[0]);
            for &i in chunk {
                if col[i] < col[lo] {
                    lo = i;
                }
                if col[i] > col[hi] {
                    hi = i;
                }
            }
            keep.push(lo);
            keep.push(hi);
        }
        keep.push(rows[0]);
        keep.push(*rows.last().unwrap());
    }
    keep.sort_unstable();
    keep.dedup();

    Series {
        step: keep.iter().map(|&i| series.step[i]).collect(),
        ts: keep.iter().map(|&i| series.ts[i]).collect(),
        metrics: keys
            .iter()
            .map(|k| {
                let col = &series.metrics[*k];
                ((*k).clone(), keep.iter().map(|&i| col[i]).collect())
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(text: &str) -> Series {
        let mut s = Series::default();
        for line in text.lines() {
            parse_line(line.as_bytes(), &mut s);
        }
        s
    }

    #[test]
    fn parses_sparse_nested_and_merged_lines() {
        let s = parse_all(
            "{\"step\": 0, \"loss\": 2.0}\n\
             {\"step\": 0, \"eval\": {\"acc\": 0.1}}\n\
             {\"step\": 1, \"loss\": NaN, \"note\": \"x\"}\n\
             not json\n\
             {\"step\": 2, \"loss\": 1.5, \"ts\": 10}\n",
        );
        assert_eq!(s.step, vec![0.0, 1.0, 2.0]);
        assert_eq!(s.metrics["loss"], vec![Some(2.0), None, Some(1.5)]);
        assert_eq!(s.metrics["eval/acc"], vec![Some(0.1), None, None]);
        assert_eq!(s.ts, vec![None, None, Some(10.0)]);
        assert!(!s.metrics.contains_key("note"));
    }

    #[test]
    fn missing_step_uses_line_index() {
        let s = parse_all("{\"a\": 1}\n{\"a\": 2}\n");
        assert_eq!(s.step, vec![0.0, 1.0]);
    }

    #[test]
    fn reads_only_complete_lines_incrementally() {
        let dir = std::env::temp_dir().join(format!("pviz-runs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(METRICS_FILE);
        fs::write(&file, "{\"step\": 0, \"a\": 1}\n{\"step\": 1, \"a\"").unwrap();
        let mut cache = Cache::default();
        assert_eq!(cache.series(&file).step, vec![0.0]);
        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        std::io::Write::write_all(&mut f, b": 2}\n").unwrap();
        assert_eq!(cache.series(&file).metrics["a"], vec![Some(1.0), Some(2.0)]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downsampling_keeps_extremes() {
        let mut s = Series::default();
        for i in 0..10_000 {
            let v = if i == 5_000 { 100.0 } else { (i % 7) as f64 };
            s.push(Some(i as f64), None, vec![("m".into(), Some(v))]);
        }
        let d = downsample(&s, &[], 100);
        assert!(d.step.len() <= 104);
        assert!(d.metrics["m"].contains(&Some(100.0)));
        assert_eq!(d.step.first(), Some(&0.0));
        assert_eq!(d.step.last(), Some(&9_999.0));
    }
}
