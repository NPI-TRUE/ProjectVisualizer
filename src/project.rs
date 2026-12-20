//! Locating, initializing and loading a pviz project (the `.viz/` folder of a repo).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Serialize;

use crate::changeset::{self, Changeset, MarkState, Overlay, Status};
use crate::model::{ApprovalMode, Architecture, CheckConfig, Config, Layout};
use crate::symbols;

pub const VIZ_DIR: &str = ".viz";
pub const CONFIG_FILE: &str = "config.yaml";
pub const ARCHITECTURE_FILE: &str = "architecture.yaml";
pub const LAYOUT_FILE: &str = "layout.json";
pub const SKETCHES_FILE: &str = "sketches.excalidraw";
pub const CHANGESETS_DIR: &str = "changesets";
pub const SCHEMAS_DIR: &str = "schemas";
pub const SERVER_FILE: &str = ".server.json";

/// Finds the project root walking up from `start`: the first directory containing
/// `.viz/`, otherwise the first containing `.git`, otherwise `start` itself.
pub fn find_root(start: &Path) -> PathBuf {
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    if let Some(dir) = start.ancestors().find(|d| d.join(VIZ_DIR).is_dir()) {
        return dir.to_path_buf();
    }
    if let Some(dir) = start.ancestors().find(|d| d.join(".git").exists()) {
        return dir.to_path_buf();
    }
    start
}

pub fn viz_dir(root: &Path) -> PathBuf {
    root.join(VIZ_DIR)
}

pub fn viz_file(root: &Path, name: &str) -> PathBuf {
    root.join(VIZ_DIR).join(name)
}

/// Writes a file atomically (temp file + rename), so watchers never see partial content.
pub fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.pviz-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    fs::write(&tmp, content).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("renaming to {}", path.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// init
// ---------------------------------------------------------------------------

pub struct InitOptions {
    pub name: Option<String>,
    pub agents: Vec<String>,
    pub approval: ApprovalMode,
}

/// Creates `.viz/` with default files. Existing files are never overwritten.
/// Returns the list of created paths (relative to root).
pub fn init(root: &Path, opts: &InitOptions) -> Result<Vec<String>> {
    let mut created = Vec::new();
    let viz = viz_dir(root);
    fs::create_dir_all(viz.join(CHANGESETS_DIR))?;
    fs::create_dir_all(viz.join(SCHEMAS_DIR))?;

    let name = opts.name.clone().unwrap_or_else(|| {
        root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project")
            .to_string()
    });

    let mut create = |rel: &str, content: String| -> Result<()> {
        let path = viz.join(rel);
        if !path.exists() {
            write_atomic(&path, content.as_bytes())?;
            created.push(format!("{VIZ_DIR}/{rel}"));
        }
        Ok(())
    };

    let agents = if opts.agents.is_empty() {
        "agents: []".to_string()
    } else {
        format!("agents: [{}]", opts.agents.join(", "))
    };
    let approval = match opts.approval {
        ApprovalMode::Always => "always",
        ApprovalMode::Optional => "optional",
        ApprovalMode::Never => "never",
    };

    create(
        CONFIG_FILE,
        format!(
            "# yaml-language-server: $schema=./schemas/config.schema.json\n\
             # pviz project settings. See `pviz schema` for the full format.\n\
             project: {name}\n\
             \n\
             # always | optional | never — must proposed changes be approved in the UI first?\n\
             approval: {approval}\n\
             \n\
             {agents}\n\
             \n\
             ui:\n\
             \x20 autostart: false\n\
             \x20 # spacing: 1.5        # distance between boxes in the automatic layout (default 1)\n\
             \x20 # edge_labels: auto   # auto | always | focus (labels only on the box under the pointer)\n\
             \x20 # editor: \"code -g {{path}}:{{line}}\"\n\
             \x20 # kinds:\n\
             \x20 #   experiment: {{ color: \"#ffec99\" }}\n\
             \x20 #   dataset: {{ color: \"#b2f2bb\", shape: ellipse }}\n\
             \n\
             # Source files that belong to no component are reported as orphans.\n\
             check:\n\
             \x20 # include: [\"configs/**/*.yaml\"]   # also check these (default: source code only)\n\
             \x20 ignore:\n\
             \x20   - \".viz/**\"\n\
             \x20   - \"**/__pycache__/**\"\n\
             \x20   - \"*.lock\"\n\
             \n\
             # Experiment runs, charted in the panel of their component.\n\
             runs: []\n\
             # runs:\n\
             #   - format: pviz-jsonl   # runs/<id>/meta.json + metrics.jsonl\n\
             #     path: runs/\n"
        ),
    )?;

    create(
        ARCHITECTURE_FILE,
        "# yaml-language-server: $schema=./schemas/architecture.schema.json\n\
         # Architecture of the project as implemented. Keep it in sync with the code.\n\
         #\n\
         # components:\n\
         #   - id: data_loader            # stable snake_case id\n\
         #     label: Data loader         # text in the box (defaults to id)\n\
         #     kind: module               # free-form: module, dataset, model, experiment...\n\
         #     group: data_pipeline       # optional, id of a group\n\
         #     description: Loads and tokenizes the dataset\n\
         #     files:                     # paths, globs, or {path, symbol}\n\
         #       - src/data/loader.py\n\
         #       - src/data/transforms/*.py\n\
         #       - { path: src/train.py, symbol: build_dataloader }\n\
         # edges:\n\
         #   - { from: data_loader, to: trainer, label: batches }\n\
         # groups:\n\
         #   - { id: data_pipeline, label: Data pipeline }\n\
         \n\
         components: []\n\
         edges: []\n\
         groups: []\n"
            .to_string(),
    )?;

    create(LAYOUT_FILE, "{\n  \"nodes\": {}\n}\n".to_string())?;
    create(
        SKETCHES_FILE,
        serde_json::to_string_pretty(&empty_sketches())? + "\n",
    )?;
    create(&format!("{CHANGESETS_DIR}/.gitkeep"), String::new())?;

    // Schemas are regenerated on every init so they follow the installed pviz version.
    for (file, schema) in crate::schemas() {
        write_atomic(&viz.join(SCHEMAS_DIR).join(file), schema.as_bytes())?;
    }

    ensure_gitignore(root)?;
    Ok(created)
}

/// Agents listed in config.yaml.
pub fn configured_agents(root: &Path) -> Vec<String> {
    fs::read_to_string(viz_file(root, CONFIG_FILE))
        .ok()
        .and_then(|t| serde_yaml::from_str::<Config>(&t).ok())
        .map(|c| c.agents)
        .unwrap_or_default()
}

/// Rewrites the `agents:` line of config.yaml, keeping the rest (and comments) untouched.
pub fn set_configured_agents(root: &Path, agents: &[String]) -> Result<()> {
    let path = viz_file(root, CONFIG_FILE);
    let text = fs::read_to_string(&path)?;
    let line = format!("agents: [{}]", agents.join(", "));
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            if l.starts_with("agents:") {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(line);
    }
    write_atomic(&path, (out.join("\n") + "\n").as_bytes())
}

pub fn empty_sketches() -> serde_json::Value {
    serde_json::json!({
        "type": "excalidraw",
        "version": 2,
        "source": "pviz",
        "elements": [],
        "files": {}
    })
}

/// Makes sure the runtime file `.viz/.server.json` is ignored by git.
fn ensure_gitignore(root: &Path) -> Result<()> {
    let entry = format!("{VIZ_DIR}/{SERVER_FILE}");
    let path = root.join(".gitignore");
    let current = fs::read_to_string(&path).unwrap_or_default();
    if current.lines().any(|l| l.trim() == entry) {
        return Ok(());
    }
    let mut new = current.clone();
    if !new.is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    new.push_str(&format!("# pviz runtime file\n{entry}\n"));
    fs::write(&path, new)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// loading
// ---------------------------------------------------------------------------

/// Everything the UI needs, serialized as JSON.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub initialized: bool,
    pub root: String,
    pub name: String,
    pub config: Option<Config>,
    pub architecture: Architecture,
    pub layout: Layout,
    pub sketches: serde_json::Value,
    /// Resolved `files` of each component, keyed by component id.
    pub files: BTreeMap<String, Vec<ResolvedFile>>,
    /// Source files of the repo that belong to no component (see `check` in config.yaml).
    pub orphans: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// All changesets, sorted by id.
    pub changesets: Vec<Changeset>,
    /// Git commit state of the completed changesets, keyed by id.
    pub commits: BTreeMap<String, changeset::CommitState>,
    /// Architecture with the open changesets applied, plus diff marks.
    pub view: Overlay,
    /// The user's ideas (`.viz/ideas/`), with their forks.
    pub ideas: Vec<crate::ideas::IdeaView>,
    /// Current git branch (`None`: detached HEAD or not a git repo).
    pub branch: Option<String>,
    /// All files of the repo (relative paths), to tell new files from edited ones.
    #[serde(skip)]
    pub index: HashSet<String>,
    /// Files linked with a `symbol`: their lines must be re-resolved when they change.
    #[serde(skip)]
    pub symbol_files: HashSet<String>,
}

impl Snapshot {
    /// Ids of the components (in the view, i.e. including open proposals) a file belongs to.
    pub fn components_of(&self, rel: &str) -> Vec<String> {
        self.files
            .iter()
            .filter(|(_, files)| files.iter().any(|f| f.matches.iter().any(|m| m == rel)))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedFile {
    /// Path or glob as written in architecture.yaml.
    pub pattern: String,
    pub symbol: Option<String>,
    /// Matching files relative to the root (empty = broken link).
    pub matches: Vec<String>,
    /// File and 1-based line where `symbol` is defined, if found.
    pub location: Option<SymbolLocation>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolLocation {
    pub path: String,
    pub line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub level: Level,
    pub source: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

/// Loads project files, remembering the last valid content so that a syntax
/// error while the agent is mid-edit doesn't blank the diagram.
pub struct Loader {
    root: PathBuf,
    last_config: Option<Config>,
    last_architecture: Option<Architecture>,
}

impl Loader {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            last_config: None,
            last_architecture: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn load(&mut self) -> Snapshot {
        let root = &self.root;
        let mut diagnostics = Vec::new();
        let initialized = viz_dir(root).is_dir();
        let dir_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project")
            .to_string();

        if !initialized {
            return Snapshot {
                initialized,
                root: root.display().to_string(),
                name: dir_name,
                config: None,
                architecture: Architecture::default(),
                layout: Layout::default(),
                sketches: empty_sketches(),
                files: BTreeMap::new(),
                orphans: Vec::new(),
                diagnostics,
                changesets: Vec::new(),
                commits: BTreeMap::new(),
                view: Overlay::default(),
                ideas: Vec::new(),
                branch: None,
                index: HashSet::new(),
                symbol_files: HashSet::new(),
            };
        }

        if let Some(cfg) = load_yaml::<Config>(root, CONFIG_FILE, &mut diagnostics) {
            self.last_config = Some(cfg);
        }
        if let Some(arch) = load_yaml::<Architecture>(root, ARCHITECTURE_FILE, &mut diagnostics) {
            self.last_architecture = Some(arch);
        }
        let config = self.last_config.clone();
        let architecture = self.last_architecture.clone().unwrap_or_default();

        let layout = load_json::<Layout>(root, LAYOUT_FILE, &mut diagnostics).unwrap_or_default();
        let sketches = load_json::<serde_json::Value>(root, SKETCHES_FILE, &mut diagnostics)
            .unwrap_or_else(empty_sketches);

        validate(&architecture, &mut diagnostics);

        let (changesets, invalid) = changeset::load_all(root);
        for (source, e) in invalid {
            diagnostics.push(error(&source, format!("invalid changeset: {e}")));
        }
        let (view, conflicts) = changeset::overlay(&architecture, &changesets);
        for (source, e) in conflicts {
            diagnostics.push(error(&source, e));
        }
        for cs in changesets.iter().filter(|c| c.status == Status::InProgress) {
            diagnostics.push(warning(
                &format!("{CHANGESETS_DIR}/{}.yaml", cs.id),
                format!("'{}' is in progress: complete it with complete_changeset", cs.title),
            ));
        }

        let commits = changeset::commit_states(root, &changesets);
        let branch = crate::ideas::current_branch(root);
        let ideas = crate::ideas::views(root, &architecture, &changesets, branch.as_deref(), &mut diagnostics);

        // Files of proposed components may not exist yet: no broken-link warnings for them.
        let proposed: HashSet<&str> = view
            .components
            .iter()
            .filter(|(_, m)| m.state != MarkState::Removed)
            .map(|(id, _)| id.as_str())
            .collect();
        let index = index_files(root);
        let files = resolve_files(root, &index, &view.architecture, &proposed, &mut diagnostics);
        let check = config.as_ref().map(|c| c.check.clone()).unwrap_or_default();
        let orphans = find_orphans(&index, &files, &check, &mut diagnostics);
        let symbol_files = files
            .values()
            .flatten()
            .filter(|f| f.symbol.is_some())
            .flat_map(|f| f.matches.iter().cloned())
            .collect();

        Snapshot {
            initialized,
            root: root.display().to_string(),
            name: config
                .as_ref()
                .map(|c| c.project.clone())
                .unwrap_or(dir_name),
            config,
            architecture,
            layout,
            sketches,
            files,
            orphans,
            diagnostics,
            changesets,
            commits,
            view,
            ideas,
            branch,
            index: index.into_iter().collect(),
            symbol_files,
        }
    }
}

fn load_yaml<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<T> {
    let path = viz_file(root, name);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            diagnostics.push(error(name, format!("cannot read the file: {e}")));
            return None;
        }
    };
    match serde_yaml::from_str::<T>(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            diagnostics.push(error(name, format!("invalid YAML: {e}")));
            None
        }
    }
}

fn load_json<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<T> {
    let path = viz_file(root, name);
    let text = fs::read_to_string(&path).ok()?;
    match serde_json::from_str::<T>(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            diagnostics.push(error(name, format!("invalid JSON: {e}")));
            None
        }
    }
}

fn error(source: &str, message: String) -> Diagnostic {
    Diagnostic {
        level: Level::Error,
        source: source.to_string(),
        message,
    }
}

fn warning(source: &str, message: String) -> Diagnostic {
    Diagnostic {
        level: Level::Warning,
        source: source.to_string(),
        message,
    }
}

fn validate(arch: &Architecture, diagnostics: &mut Vec<Diagnostic>) {
    let mut ids = HashSet::new();
    for c in &arch.components {
        if !ids.insert(c.id.as_str()) {
            diagnostics.push(error(
                ARCHITECTURE_FILE,
                format!("duplicate component id: '{}'", c.id),
            ));
        }
    }
    let groups: HashSet<&str> = arch.groups.iter().map(|g| g.id.as_str()).collect();
    for c in &arch.components {
        if let Some(g) = &c.group
            && !groups.contains(g.as_str()) {
                diagnostics.push(warning(
                    ARCHITECTURE_FILE,
                    format!("component '{}' uses the unknown group '{g}'", c.id),
                ));
            }
    }
    for e in &arch.edges {
        for end in [&e.from, &e.to] {
            if !ids.contains(end.as_str()) {
                diagnostics.push(error(
                    ARCHITECTURE_FILE,
                    format!(
                        "edge {} → {} uses the unknown component '{end}'",
                        e.from, e.to
                    ),
                ));
            }
        }
    }
}

fn is_glob(pattern: &str) -> bool {
    pattern.contains(['*', '?', '[', '{'])
}

/// Lists all files of the repo (respecting .gitignore), relative, with `/` separators.
fn index_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file())
            && let Ok(rel) = entry.path().strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
    }
    out.sort();
    out
}

/// All folders of the repo not ignored by git (absolute), except `.git` and `.viz`:
/// the ones the server watches for live activity.
pub fn index_dirs(root: &Path) -> Vec<PathBuf> {
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git" && e.file_name() != VIZ_DIR)
        .build();
    walker
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_dir()))
        .map(|e| e.into_path())
        .collect()
}

fn resolve_files(
    root: &Path,
    index: &[String],
    arch: &Architecture,
    skip_warnings: &HashSet<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<String, Vec<ResolvedFile>> {
    let mut out = BTreeMap::new();

    for c in &arch.components {
        let mut resolved = Vec::new();
        for f in &c.files {
            let pattern = f.path().trim_start_matches("./").to_string();
            let matches: Vec<String> = if is_glob(&pattern) {
                match GlobBuilder::new(&pattern).literal_separator(true).build() {
                    Ok(glob) => {
                        let m = glob.compile_matcher();
                        index.iter().filter(|p| m.is_match(p)).cloned().collect()
                    }
                    Err(e) => {
                        diagnostics.push(error(
                            ARCHITECTURE_FILE,
                            format!("invalid glob '{pattern}' in '{}': {e}", c.id),
                        ));
                        Vec::new()
                    }
                }
            } else {
                let abs = root.join(&pattern);
                if abs.is_file() {
                    vec![pattern.clone()]
                } else if abs.is_dir() {
                    let prefix = format!("{}/", pattern.trim_end_matches('/'));
                    index
                        .iter()
                        .filter(|p| p.starts_with(&prefix))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                }
            };
            if matches.is_empty() && !skip_warnings.contains(c.id.as_str()) {
                diagnostics.push(warning(
                    ARCHITECTURE_FILE,
                    format!(
                        "broken link: '{pattern}' (component '{}') matches no file",
                        c.id
                    ),
                ));
            }
            let symbol = f.symbol().map(str::to_string);
            let location = symbol
                .as_deref()
                .and_then(|s| locate_symbol(root, &matches, s));
            if let Some(s) = &symbol
                && location.is_none()
                && matches.iter().any(|m| symbols::supported(Path::new(m)))
                && !skip_warnings.contains(c.id.as_str())
            {
                diagnostics.push(warning(
                    ARCHITECTURE_FILE,
                    format!("broken link: symbol '{s}' not found in '{pattern}' (component '{}')", c.id),
                ));
            }
            resolved.push(ResolvedFile {
                pattern,
                symbol,
                matches,
                location,
            });
        }
        out.insert(c.id.clone(), resolved);
    }
    out
}

/// First definition of `symbol` among the given files.
fn locate_symbol(root: &Path, files: &[String], symbol: &str) -> Option<SymbolLocation> {
    files.iter().find_map(|f| {
        let outline = symbols::outline(&root.join(f))?;
        let s = symbols::find(&outline, symbol)?;
        Some(SymbolLocation {
            path: f.clone(),
            line: s.line,
            end_line: s.end_line,
        })
    })
}

// ---------------------------------------------------------------------------
// orphan files
// ---------------------------------------------------------------------------

/// Extensions of source code files: by default only these must belong to a component.
const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "py", "pyi", "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "go", "java", "kt",
    "kts", "scala", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "cu", "cuh", "cs", "fs", "rb",
    "php", "swift", "m", "mm", "lua", "r", "jl", "sh", "bash", "zsh", "ps1", "sql", "vue",
    "svelte", "dart", "ex", "exs", "erl", "hs", "ml", "clj", "zig", "nim", "proto",
];

/// Above this number of orphans, diagnostics are grouped by folder.
const MAX_ORPHAN_DIAGNOSTICS: usize = 10;

/// Which files must belong to a component, from `check` in config.yaml.
pub struct OrphanRules {
    ignore: GlobSet,
    include: GlobSet,
}

impl OrphanRules {
    pub fn new(check: &CheckConfig, diagnostics: &mut Vec<Diagnostic>) -> Self {
        let mut build = |patterns: &[String], what: &str| {
            let mut b = GlobSetBuilder::new();
            for p in patterns {
                let p = p.trim_start_matches("./").trim_end_matches('/');
                // Like .gitignore: a pattern without `/` matches at any depth; a folder
                // matches everything inside it.
                let mut variants = vec![p.to_string(), format!("{p}/**")];
                if !p.contains('/') {
                    variants.push(format!("**/{p}"));
                    variants.push(format!("**/{p}/**"));
                }
                for v in variants {
                    match GlobBuilder::new(&v).literal_separator(true).build() {
                        Ok(g) => {
                            b.add(g);
                        }
                        Err(e) => {
                            diagnostics.push(error(CONFIG_FILE, format!("invalid {what} glob '{p}': {e}")));
                            break;
                        }
                    }
                }
            }
            b.build().unwrap_or_else(|_| GlobSet::empty())
        };
        Self {
            ignore: build(&check.ignore, "check.ignore"),
            include: build(&check.include, "check.include"),
        }
    }

    /// True if `rel` must belong to some component.
    pub fn applies(&self, rel: &str) -> bool {
        if rel.starts_with(".viz/") || self.ignore.is_match(rel) {
            return false;
        }
        let ext = Path::new(rel)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        ext.is_some_and(|e| SOURCE_EXTENSIONS.contains(&e.as_str())) || self.include.is_match(rel)
    }
}

fn find_orphans(
    index: &[String],
    files: &BTreeMap<String, Vec<ResolvedFile>>,
    check: &CheckConfig,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<String> {
    let rules = OrphanRules::new(check, diagnostics);
    let linked: HashSet<&str> = files
        .values()
        .flatten()
        .flat_map(|f| f.matches.iter().map(String::as_str))
        .collect();
    let orphans: Vec<String> = index
        .iter()
        .filter(|p| !linked.contains(p.as_str()) && rules.applies(p))
        .cloned()
        .collect();

    const HINT: &str = "add it to the `files` of a component (with a proposal) or to `check.ignore`";
    if orphans.len() <= MAX_ORPHAN_DIAGNOSTICS {
        for o in &orphans {
            diagnostics.push(warning(o, format!("orphan file: it belongs to no component; {HINT}")));
        }
    } else {
        let mut by_dir: BTreeMap<&str, usize> = BTreeMap::new();
        for o in &orphans {
            let dir = o.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
            *by_dir.entry(dir).or_default() += 1;
        }
        for (dir, n) in by_dir {
            diagnostics.push(warning(
                &format!("{dir}/"),
                format!(
                    "{n} orphan {}: {}; {HINT}",
                    if n == 1 { "file" } else { "files" },
                    orphans
                        .iter()
                        .filter(|o| o.rsplit_once('/').map(|(d, _)| d).unwrap_or(".") == dir)
                        .take(5)
                        .map(|o| o.rsplit('/').next().unwrap_or(o))
                        .collect::<Vec<_>>()
                        .join(", ")
                        + if n > 5 { ", …" } else { "" }
                ),
            ));
        }
    }
    orphans
}
