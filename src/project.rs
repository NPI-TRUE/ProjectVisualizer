//! Locating, initializing and loading a pviz project (the `.viz/` folder of a repo).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use globset::GlobBuilder;
use serde::Serialize;

use crate::changeset::{self, Changeset, MarkState, Overlay, Status};
use crate::model::{ApprovalMode, Architecture, Config, Layout};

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
             \x20 # spacing: 1.5        # distanza tra i blocchi nel layout automatico (default 1)\n\
             \x20 # editor: \"code -g {{path}}:{{line}}\"\n\
             \x20 # kinds:\n\
             \x20 #   experiment: {{ color: \"#ffec99\" }}\n\
             \x20 #   dataset: {{ color: \"#b2f2bb\", shape: ellipse }}\n\
             \n\
             check:\n\
             \x20 ignore:\n\
             \x20   - \".viz/**\"\n\
             \x20   - \"**/__pycache__/**\"\n\
             \x20   - \"*.lock\"\n\
             \n\
             runs: []\n\
             # runs:\n\
             #   - format: wandb-local\n\
             #     path: wandb/\n"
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
    pub diagnostics: Vec<Diagnostic>,
    /// All changesets, sorted by id.
    pub changesets: Vec<Changeset>,
    /// Architecture with the open changesets applied, plus diff marks.
    pub view: Overlay,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedFile {
    /// Path or glob as written in architecture.yaml.
    pub pattern: String,
    pub symbol: Option<String>,
    /// Matching files relative to the root (empty = broken link).
    pub matches: Vec<String>,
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
                diagnostics,
                changesets: Vec::new(),
                view: Overlay::default(),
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
            diagnostics.push(error(&source, format!("changeset non valido: {e}")));
        }
        let (view, conflicts) = changeset::overlay(&architecture, &changesets);
        for (source, e) in conflicts {
            diagnostics.push(error(&source, e));
        }
        for cs in changesets.iter().filter(|c| c.status == Status::InProgress) {
            diagnostics.push(warning(
                &format!("{CHANGESETS_DIR}/{}.yaml", cs.id),
                format!("'{}' è in corso: va completato con complete_changeset", cs.title),
            ));
        }

        // Files of proposed components may not exist yet: no broken-link warnings for them.
        let proposed: HashSet<&str> = view
            .components
            .iter()
            .filter(|(_, m)| m.state != MarkState::Removed)
            .map(|(id, _)| id.as_str())
            .collect();
        let files = resolve_files(root, &view.architecture, &proposed, &mut diagnostics);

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
            diagnostics,
            changesets,
            view,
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
            diagnostics.push(error(name, format!("impossibile leggere il file: {e}")));
            return None;
        }
    };
    match serde_yaml::from_str::<T>(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            diagnostics.push(error(name, format!("YAML non valido: {e}")));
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
            diagnostics.push(error(name, format!("JSON non valido: {e}")));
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
                format!("id di componente duplicato: '{}'", c.id),
            ));
        }
    }
    let groups: HashSet<&str> = arch.groups.iter().map(|g| g.id.as_str()).collect();
    for c in &arch.components {
        if let Some(g) = &c.group
            && !groups.contains(g.as_str()) {
                diagnostics.push(warning(
                    ARCHITECTURE_FILE,
                    format!("il componente '{}' usa il gruppo inesistente '{g}'", c.id),
                ));
            }
    }
    for e in &arch.edges {
        for end in [&e.from, &e.to] {
            if !ids.contains(end.as_str()) {
                diagnostics.push(error(
                    ARCHITECTURE_FILE,
                    format!(
                        "il collegamento {} → {} usa il componente inesistente '{end}'",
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

fn resolve_files(
    root: &Path,
    arch: &Architecture,
    skip_warnings: &HashSet<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<String, Vec<ResolvedFile>> {
    let mut index: Option<Vec<String>> = None;
    let mut out = BTreeMap::new();

    for c in &arch.components {
        let mut resolved = Vec::new();
        for f in &c.files {
            let pattern = f.path().trim_start_matches("./").to_string();
            let matches = if is_glob(&pattern) {
                let index = index.get_or_insert_with(|| index_files(root));
                match GlobBuilder::new(&pattern).literal_separator(true).build() {
                    Ok(glob) => {
                        let m = glob.compile_matcher();
                        index.iter().filter(|p| m.is_match(p)).cloned().collect()
                    }
                    Err(e) => {
                        diagnostics.push(error(
                            ARCHITECTURE_FILE,
                            format!("glob non valido '{pattern}' in '{}': {e}", c.id),
                        ));
                        Vec::new()
                    }
                }
            } else {
                let abs = root.join(&pattern);
                if abs.is_file() {
                    vec![pattern.clone()]
                } else if abs.is_dir() {
                    let index = index.get_or_insert_with(|| index_files(root));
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
                        "collegamento rotto: '{pattern}' (componente '{}') non corrisponde a nessun file",
                        c.id
                    ),
                ));
            }
            resolved.push(ResolvedFile {
                pattern,
                symbol: f.symbol().map(str::to_string),
                matches,
            });
        }
        out.insert(c.id.clone(), resolved);
    }
    out
}
