//! Changesets: proposed modifications of the architecture (`.viz/changesets/cs-NNNN.yaml`).
//!
//! `architecture.yaml` only contains what is implemented. Every structural change goes
//! through a changeset: it is shown in the UI as a diff overlay, possibly approved by the
//! user, implemented by the agent and finally merged into `architecture.yaml`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Architecture, Component, Edge, FileRef, Group};
use crate::project::{self, ARCHITECTURE_FILE, CHANGESETS_DIR};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Changeset {
    /// `cs-NNNN`, also the file name.
    pub id: String,
    /// Short description of the change.
    pub title: String,
    /// Why the change is needed / what the user asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub origin: Origin,
    /// Who created it: an agent name or `user`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub status: Status,
    /// RFC 3339 timestamps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// Decision of the user in the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(default)]
    pub operations: Vec<Operation>,
    /// Canvas proposals: the Excalidraw elements drawn by the user, as they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<serde_json::Value>,
    /// Proposals created from an idea (`.viz/ideas/`): its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idea: Option<String>,
    /// Files that already had uncommitted changes when the implementation started (path →
    /// git blob hash of their content, empty if deleted). The commit dialog leaves them out
    /// unless they changed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Described in the conversation with the agent.
    #[default]
    Chat,
    /// Drawn by the user on the canvas.
    Canvas,
    /// Created from one of the user's ideas.
    Idea,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Not submitted yet (e.g. a canvas proposal the agent still has to refine).
    Draft,
    /// Waiting for the user's approval.
    Pending,
    /// Approved, not started.
    Approved,
    /// Being implemented.
    InProgress,
    /// Implemented and merged into architecture.yaml.
    Done,
    Rejected,
}

impl Status {
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Status::Draft | Status::Pending | Status::Approved | Status::InProgress
        )
    }
    pub fn label(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Pending => "pending",
            Status::Approved => "approved",
            Status::InProgress => "in_progress",
            Status::Done => "done",
            Status::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Review {
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
}

/// One modification of the architecture.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    AddComponent { component: Component },
    /// Changes only the fields present in `set`.
    ModifyComponent { id: String, set: ComponentPatch },
    /// Also removes the edges connected to the component.
    RemoveComponent { id: String },
    AddEdge { edge: Edge },
    /// Removes the edges between `from` and `to`.
    RemoveEdge { edge: EdgeRef },
    AddGroup { group: Group },
    /// Changes only the fields present in `set`.
    ModifyGroup { id: String, set: GroupPatch },
    /// Components of the group stay, without a group.
    RemoveGroup { id: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct GroupPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl GroupPatch {
    fn apply(&self, g: &mut Group) {
        if let Some(v) = &self.label {
            g.label = non_empty(v);
        }
    }
}

/// In a patch, an empty string removes an optional field.
fn non_empty(v: &str) -> Option<String> {
    (!v.is_empty()).then(|| v.to_string())
}

/// Fields to change; an empty string removes an optional text field.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ComponentPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Replaces the whole list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Vec<String>>,
}

impl ComponentPatch {
    fn apply(&self, c: &mut Component) {
        if let Some(v) = &self.label {
            c.label = non_empty(v);
        }
        if let Some(v) = &self.kind {
            c.kind = non_empty(v);
        }
        if let Some(v) = &self.group {
            c.group = non_empty(v);
        }
        if let Some(v) = &self.description {
            c.description = non_empty(v);
        }
        if let Some(v) = &self.files {
            c.files = v.clone();
        }
        if let Some(v) = &self.runs {
            c.runs = non_empty(v);
        }
        if let Some(v) = &self.metrics {
            c.metrics = v.clone();
        }
    }

    pub fn fields(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |present: bool, name: &str| {
            if present {
                out.push(name.to_string());
            }
        };
        push(self.label.is_some(), "label");
        push(self.kind.is_some(), "kind");
        push(self.group.is_some(), "group");
        push(self.description.is_some(), "description");
        push(self.files.is_some(), "files");
        push(self.runs.is_some(), "runs");
        push(self.metrics.is_some(), "metrics");
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EdgeRef {
    pub from: String,
    pub to: String,
}

pub fn edge_key(from: &str, to: &str) -> String {
    format!("{from}->{to}")
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

// ---------------------------------------------------------------------------
// storage
// ---------------------------------------------------------------------------

pub fn dir(root: &Path) -> PathBuf {
    project::viz_dir(root).join(CHANGESETS_DIR)
}

pub fn path(root: &Path, id: &str) -> PathBuf {
    dir(root).join(format!("{id}.yaml"))
}

/// Loads all changesets sorted by id. Invalid files are returned as errors.
pub fn load_all(root: &Path) -> (Vec<Changeset>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let Ok(entries) = fs::read_dir(dir(root)) else {
        return (out, errors);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("yaml") {
            continue;
        }
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        match fs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_yaml::from_str::<Changeset>(&t).map_err(|e| e.to_string()))
        {
            Ok(cs) => out.push(cs),
            Err(e) => errors.push((format!("{CHANGESETS_DIR}/{name}"), e)),
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    (out, errors)
}

pub fn load(root: &Path, id: &str) -> Result<Changeset> {
    let p = path(root, id);
    let text = fs::read_to_string(&p).with_context(|| format!("changeset '{id}' not found"))?;
    serde_yaml::from_str(&text).with_context(|| format!("invalid {id}.yaml"))
}

pub fn save(root: &Path, cs: &Changeset) -> Result<()> {
    let yaml = serde_yaml::to_string(cs)?;
    project::write_atomic(&path(root, &cs.id), yaml.as_bytes())
}

pub fn next_id(root: &Path) -> String {
    let (all, _) = load_all(root);
    let max = all
        .iter()
        .filter_map(|c| c.id.strip_prefix("cs-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("cs-{:04}", max + 1)
}

// ---------------------------------------------------------------------------
// applying
// ---------------------------------------------------------------------------

/// Applies operations for real (used when a changeset is completed).
pub fn apply(arch: &Architecture, ops: &[Operation], origin: &str) -> Result<Architecture, Vec<String>> {
    let mut a = arch.clone();
    let mut errors = Vec::new();
    let has = |a: &Architecture, id: &str| a.components.iter().any(|c| c.id == id);

    for op in ops {
        match op {
            Operation::AddComponent { component } => {
                if has(&a, &component.id) {
                    errors.push(format!("component '{}' already exists", component.id));
                } else {
                    let mut c = component.clone();
                    c.origin.get_or_insert_with(|| origin.to_string());
                    a.components.push(c);
                }
            }
            Operation::ModifyComponent { id, set } => {
                match a.components.iter_mut().find(|c| &c.id == id) {
                    Some(c) => set.apply(c),
                    None => errors.push(format!("modify: component '{id}' does not exist")),
                }
            }
            Operation::RemoveComponent { id } => {
                if has(&a, id) {
                    a.components.retain(|c| &c.id != id);
                    a.edges.retain(|e| &e.from != id && &e.to != id);
                } else {
                    errors.push(format!("remove: component '{id}' does not exist"));
                }
            }
            Operation::AddEdge { edge } => {
                for end in [&edge.from, &edge.to] {
                    if !has(&a, end) {
                        errors.push(format!(
                            "add_edge {} → {}: component '{end}' does not exist",
                            edge.from, edge.to
                        ));
                    }
                }
                if a.edges
                    .iter()
                    .any(|e| e.from == edge.from && e.to == edge.to && e.label == edge.label)
                {
                    errors.push(format!(
                        "edge {} → {} already exists",
                        edge.from, edge.to
                    ));
                } else {
                    a.edges.push(edge.clone());
                }
            }
            Operation::RemoveEdge { edge } => {
                let before = a.edges.len();
                a.edges.retain(|e| !(e.from == edge.from && e.to == edge.to));
                if a.edges.len() == before {
                    errors.push(format!(
                        "remove_edge: no edge {} → {}",
                        edge.from, edge.to
                    ));
                }
            }
            Operation::AddGroup { group } => {
                if a.groups.iter().any(|g| g.id == group.id) {
                    errors.push(format!("group '{}' already exists", group.id));
                } else {
                    a.groups.push(group.clone());
                }
            }
            Operation::RemoveGroup { id } => {
                if a.groups.iter().any(|g| &g.id == id) {
                    a.groups.retain(|g| &g.id != id);
                    for c in &mut a.components {
                        if c.group.as_deref() == Some(id) {
                            c.group = None;
                        }
                    }
                } else {
                    errors.push(format!("remove_group: group '{id}' does not exist"));
                }
            }
            Operation::ModifyGroup { id, set } => match a.groups.iter_mut().find(|g| &g.id == id) {
                Some(g) => set.apply(g),
                None => errors.push(format!("modify_group: group '{id}' does not exist")),
            },
        }
    }
    if errors.is_empty() { Ok(a) } else { Err(errors) }
}

/// Architecture as it would be with all open changesets, plus what changed.
/// Removed items are kept (marked) so that the UI can show them crossed out.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Overlay {
    pub architecture: Architecture,
    pub components: BTreeMap<String, Mark>,
    /// Keyed by `from->to`.
    pub edges: BTreeMap<String, Mark>,
    pub groups: BTreeMap<String, Mark>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mark {
    pub state: MarkState,
    pub changeset: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkState {
    Added,
    Modified,
    Removed,
}

/// Builds the overlay of the open changesets; conflicts are returned as (source, message).
pub fn overlay(arch: &Architecture, changesets: &[Changeset]) -> (Overlay, Vec<(String, String)>) {
    let mut o = Overlay {
        architecture: arch.clone(),
        ..Default::default()
    };
    let mut problems = Vec::new();

    for cs in changesets.iter().filter(|c| c.status.is_open()) {
        let source = format!("{CHANGESETS_DIR}/{}.yaml", cs.id);
        let mark = |state: MarkState, fields: Vec<String>| Mark {
            state,
            changeset: cs.id.clone(),
            status: cs.status,
            fields,
        };
        let a = &mut o.architecture;
        for op in &cs.operations {
            match op {
                Operation::AddComponent { component } => {
                    if a.components.iter().any(|c| c.id == component.id) {
                        problems.push((source.clone(), format!("component '{}' already exists", component.id)));
                    } else {
                        a.components.push(component.clone());
                        o.components.insert(component.id.clone(), mark(MarkState::Added, vec![]));
                    }
                }
                Operation::ModifyComponent { id, set } => {
                    match a.components.iter_mut().find(|c| &c.id == id) {
                        Some(c) => {
                            set.apply(c);
                            let added = o
                                .components
                                .get(id)
                                .is_some_and(|m| m.state == MarkState::Added);
                            if !added {
                                o.components.insert(id.clone(), mark(MarkState::Modified, set.fields()));
                            }
                        }
                        None => problems.push((source.clone(), format!("component '{id}' does not exist"))),
                    }
                }
                Operation::RemoveComponent { id } => {
                    if a.components.iter().any(|c| &c.id == id) {
                        o.components.insert(id.clone(), mark(MarkState::Removed, vec![]));
                        for e in a.edges.iter().filter(|e| &e.from == id || &e.to == id) {
                            o.edges.insert(edge_key(&e.from, &e.to), mark(MarkState::Removed, vec![]));
                        }
                    } else {
                        problems.push((source.clone(), format!("component '{id}' does not exist")));
                    }
                }
                Operation::AddEdge { edge } => {
                    let ok = [&edge.from, &edge.to]
                        .iter()
                        .all(|end| a.components.iter().any(|c| &c.id == *end));
                    if ok {
                        a.edges.push(edge.clone());
                        o.edges.insert(edge_key(&edge.from, &edge.to), mark(MarkState::Added, vec![]));
                    } else {
                        problems.push((
                            source.clone(),
                            format!("edge {} → {} uses an unknown component", edge.from, edge.to),
                        ));
                    }
                }
                Operation::RemoveEdge { edge } => {
                    if a.edges.iter().any(|e| e.from == edge.from && e.to == edge.to) {
                        o.edges.insert(edge_key(&edge.from, &edge.to), mark(MarkState::Removed, vec![]));
                    } else {
                        problems.push((
                            source.clone(),
                            format!("no edge {} → {}", edge.from, edge.to),
                        ));
                    }
                }
                Operation::AddGroup { group } => {
                    if a.groups.iter().any(|g| g.id == group.id) {
                        problems.push((source.clone(), format!("group '{}' already exists", group.id)));
                    } else {
                        a.groups.push(group.clone());
                        o.groups.insert(group.id.clone(), mark(MarkState::Added, vec![]));
                    }
                }
                Operation::RemoveGroup { id } => {
                    if a.groups.iter().any(|g| &g.id == id) {
                        o.groups.insert(id.clone(), mark(MarkState::Removed, vec![]));
                    } else {
                        problems.push((source.clone(), format!("group '{id}' does not exist")));
                    }
                }
                Operation::ModifyGroup { id, set } => match a.groups.iter_mut().find(|g| &g.id == id) {
                    Some(g) => {
                        set.apply(g);
                        if !o.groups.get(id).is_some_and(|m| m.state == MarkState::Added) {
                            o.groups.insert(id.clone(), mark(MarkState::Modified, vec!["label".into()]));
                        }
                    }
                    None => problems.push((source.clone(), format!("group '{id}' does not exist"))),
                },
            }
        }
    }
    (o, problems)
}

/// Writes `architecture.yaml`, keeping the leading comment block of the current file.
pub fn write_architecture(root: &Path, arch: &Architecture) -> Result<()> {
    let p = project::viz_file(root, ARCHITECTURE_FILE);
    let current = fs::read_to_string(&p).unwrap_or_default();
    let header: String = current
        .lines()
        .take_while(|l| l.starts_with('#') || l.trim().is_empty())
        .filter(|l| l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect();
    let body = serde_yaml::to_string(arch)?;
    project::write_atomic(&p, format!("{header}\n{body}").as_bytes())
}

/// Merges a changeset into architecture.yaml and marks it done.
pub fn complete(root: &Path, id: &str) -> Result<Changeset> {
    let mut cs = load(root, id)?;
    if !cs.status.is_open() {
        bail!("{id} is already {}", cs.status.label());
    }
    let arch = load_architecture(root)?;
    let new = apply(&arch, &cs.operations, &cs.id)
        .map_err(|errs| anyhow!("cannot apply {id}:\n- {}", errs.join("\n- ")))?;
    write_architecture(root, &new)?;
    cs.status = Status::Done;
    cs.updated = Some(now());
    save(root, &cs)?;
    Ok(cs)
}

pub fn load_architecture(root: &Path) -> Result<Architecture> {
    let text = fs::read_to_string(project::viz_file(root, ARCHITECTURE_FILE))
        .context("cannot read architecture.yaml")?;
    serde_yaml::from_str(&text).context("invalid architecture.yaml")
}

/// Human readable one-line description of an operation.
pub fn describe(op: &Operation) -> String {
    match op {
        Operation::AddComponent { component } => format!(
            "+ component '{}' ({})",
            component.id,
            component.label.as_deref().unwrap_or(&component.id)
        ),
        Operation::ModifyComponent { id, set } => {
            format!("~ component '{id}': {}", set.fields().join(", "))
        }
        Operation::RemoveComponent { id } => format!("- component '{id}'"),
        Operation::AddEdge { edge } => format!("+ edge {} → {}", edge.from, edge.to),
        Operation::RemoveEdge { edge } => format!("- edge {} → {}", edge.from, edge.to),
        Operation::AddGroup { group } => format!("+ group '{}'", group.id),
        Operation::ModifyGroup { id, .. } => format!("~ group '{id}': label"),
        Operation::RemoveGroup { id } => format!("- group '{id}'"),
    }
}

// ---------------------------------------------------------------------------
// git: baseline, commit state and commit of a completed proposal
// ---------------------------------------------------------------------------

/// Commit state of a completed changeset, derived from git.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CommitState {
    /// Its `cs-NNNN.yaml` is untracked or modified: the work is not committed yet.
    Uncommitted,
    /// Short SHA of the last commit that touched its `cs-NNNN.yaml`.
    Committed { sha: String },
}

/// Runs git in `root`. Ok(stdout) on success, Err(stderr) otherwise.
fn git_raw(root: &Path, args: &[&str], stdin: Option<&str>) -> Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("--literal-pathspecs")
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run git")?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        bail!("git {} failed: {}", args[0], if err.is_empty() { msg } else { err });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Files with uncommitted changes under `root` (relative to it), with their two-letter
/// porcelain code (` M`, `A `, `??`, ` D`...). `None` outside a git repo.
pub fn dirty_files(root: &Path) -> Option<Vec<(String, String)>> {
    dirty_files_in(root, ".")
}

/// [`dirty_files`] limited to `pathspec` (relative to `root`).
fn dirty_files_in(root: &Path, pathspec: &str) -> Option<Vec<(String, String)>> {
    // Porcelain paths are relative to the repository root, pathspecs to `root`.
    let prefix = git_raw(root, &["rev-parse", "--show-prefix"], None).ok()?;
    let prefix = prefix.trim_end_matches('\n');
    let out = git_raw(
        root,
        &["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--", pathspec],
        None,
    )
    .ok()?;
    Some(
        out.split('\0')
            .filter(|e| e.len() > 3)
            .filter_map(|e| {
                let path = e[3..].strip_prefix(prefix)?;
                Some((e[..2].to_string(), path.to_string()))
            })
            .collect(),
    )
}

/// Git blob hashes of the current content of `paths` (empty string for missing files).
fn content_hashes(root: &Path, paths: &[String]) -> BTreeMap<String, String> {
    let existing: Vec<&String> = paths.iter().filter(|p| root.join(p).is_file()).collect();
    let input: String = existing.iter().map(|p| format!("{p}\n")).collect();
    let hashes = if existing.is_empty() {
        String::new()
    } else {
        git_raw(root, &["hash-object", "--stdin-paths"], Some(&input)).unwrap_or_default()
    };
    let mut out: BTreeMap<String, String> = paths.iter().map(|p| (p.clone(), String::new())).collect();
    for (p, h) in existing.iter().zip(hashes.lines()) {
        out.insert((*p).clone(), h.to_string());
    }
    out
}

/// Records which files are already dirty when the implementation of `cs` starts.
pub fn record_baseline(root: &Path, cs: &mut Changeset) {
    if let Some(dirty) = dirty_files(root) {
        // Always part of the commit: no need to remember them.
        let own = [
            format!("{}/{ARCHITECTURE_FILE}", project::VIZ_DIR),
            format!("{}/{CHANGESETS_DIR}/{}.yaml", project::VIZ_DIR, cs.id),
        ];
        let paths: Vec<String> = dirty.into_iter().map(|(_, p)| p).filter(|p| !own.contains(p)).collect();
        cs.baseline = Some(content_hashes(root, &paths));
    }
}

/// Commit state of the completed changesets (missing: not a git repo, or ignored by git).
pub fn commit_states(root: &Path, changesets: &[Changeset]) -> BTreeMap<String, CommitState> {
    let mut out = BTreeMap::new();
    let done: Vec<&Changeset> = changesets.iter().filter(|c| c.status == Status::Done).collect();
    if done.is_empty() {
        return out;
    }
    let dir = format!("{}/{CHANGESETS_DIR}", project::VIZ_DIR);
    let Some(dirty) = dirty_files_in(root, &dir) else {
        return out;
    };
    let rel = |id: &str| format!("{dir}/{id}.yaml");
    let dirty: std::collections::HashSet<String> = dirty.into_iter().map(|(_, p)| p).collect();
    // Newest first: the first commit listing a file is the last one that touched it.
    let log = git_raw(
        root,
        &["log", "--max-count=2000", "--format=%x00%h", "--name-only", "--relative", "--", &dir],
        None,
    )
    .unwrap_or_default();
    let mut last_commit: BTreeMap<String, String> = BTreeMap::new();
    for entry in log.split('\0').filter(|e| !e.trim().is_empty()) {
        let mut lines = entry.lines();
        let Some(sha) = lines.next() else { continue };
        for f in lines.filter(|l| !l.is_empty()) {
            last_commit.entry(f.to_string()).or_insert_with(|| sha.to_string());
        }
    }
    let recorded = recorded_commits(root);
    for cs in done {
        let file = rel(&cs.id);
        let dirty = dirty.contains(&file);
        // A clean, committed file wins; otherwise the commit made from the dialog, which may
        // have left the `.viz/` files out (e.g. `.viz/` is not versioned in this repo).
        let sha = (!dirty).then(|| last_commit.get(&file)).flatten().or_else(|| recorded.get(&cs.id));
        if let Some(sha) = sha {
            out.insert(cs.id.clone(), CommitState::Committed { sha: sha.clone() });
        } else if dirty {
            out.insert(cs.id.clone(), CommitState::Uncommitted);
        }
    }
    out
}

/// Where the commits made from the commit dialog are recorded (`cs id → short SHA`): inside
/// the git dir, so it is local to the clone and never committed.
fn recorded_commits_file(root: &Path) -> Option<PathBuf> {
    let path = git_raw(root, &["rev-parse", "--git-path", "pviz/commits.json"], None).ok()?;
    Some(root.join(path.trim_end_matches('\n')))
}

fn recorded_commits(root: &Path) -> BTreeMap<String, String> {
    recorded_commits_file(root)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn record_commit(root: &Path, id: &str, sha: &str) -> Result<()> {
    let path = recorded_commits_file(root).ok_or_else(|| anyhow!("git rev-parse --git-path failed"))?;
    let mut map = recorded_commits(root);
    map.insert(id.to_string(), sha.to_string());
    project::write_atomic(&path, &serde_json::to_vec_pretty(&map)?)
}

/// A file the commit of a changeset may include.
#[derive(Debug, Clone, Serialize)]
pub struct CommitFile {
    pub path: String,
    /// Porcelain code: ` M`, `A `, `??`, ` D`...
    pub code: String,
    /// Pre-selected in the dialog.
    pub selected: bool,
    /// Already modified, with this same content, when the implementation started.
    pub before: bool,
    /// Lines added and removed with respect to `HEAD` (both 0 for binary files).
    pub added: u64,
    pub removed: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommitPlan {
    pub message: String,
    pub files: Vec<CommitFile>,
    /// The changeset has no baseline (implementation started without `in_progress`, or an
    /// older pviz): every changed file is pre-selected.
    pub no_baseline: bool,
    /// No file of `.viz/` is tracked by git: its files are not pre-selected (listed last).
    pub viz_unversioned: bool,
}

/// Proposed message and files for the commit of a completed changeset.
pub fn commit_plan(root: &Path, cs: &Changeset) -> Result<CommitPlan> {
    if cs.status != Status::Done {
        bail!("{} is {}: only completed proposals can be committed", cs.id, cs.status.label());
    }
    let dirty = dirty_files(root).ok_or_else(|| anyhow!("this project is not in a git repository"))?;
    let always = [
        format!("{}/{ARCHITECTURE_FILE}", project::VIZ_DIR),
        format!("{}/{CHANGESETS_DIR}/{}.yaml", project::VIZ_DIR, cs.id),
    ];
    let paths: Vec<String> = dirty.iter().map(|(_, p)| p.clone()).collect();
    let now = cs.baseline.as_ref().map(|_| content_hashes(root, &paths)).unwrap_or_default();
    // A repo that does not version `.viz/`: its files stay out of the commit unless picked.
    let viz_unversioned = git_raw(root, &["ls-files", "--", project::VIZ_DIR], None)
        .is_ok_and(|out| out.trim().is_empty());
    let in_viz = |p: &str| p.starts_with(&format!("{}/", project::VIZ_DIR));
    let tracked = line_counts(root)?;
    let mut files: Vec<CommitFile> = dirty
        .into_iter()
        .map(|(code, path)| {
            let before = cs
                .baseline
                .as_ref()
                .and_then(|b| b.get(&path))
                .is_some_and(|h| now.get(&path) == Some(h));
            let selected = if viz_unversioned && in_viz(&path) {
                false
            } else {
                always.contains(&path) || !before
            };
            let (added, removed) = match tracked.get(&path) {
                Some(&counts) => counts,
                None if code == "??" => (untracked_lines(&root.join(&path)), 0),
                None => (0, 0),
            };
            CommitFile { path, code, selected, before, added, removed }
        })
        .collect();
    if viz_unversioned {
        files.sort_by_key(|f| in_viz(&f.path)); // stable: the rest keeps git's order
    }

    let mut message = cs.title.trim().to_string();
    if let Some(summary) = cs.note.as_deref().map(first_sentence).filter(|n| !n.is_empty()) {
        message.push_str("\n\n");
        message.push_str(summary);
    }
    Ok(CommitPlan { message, files, no_baseline: cs.baseline.is_none(), viz_unversioned })
}

/// Lines added and removed in each tracked file with respect to `HEAD` (path → counts).
fn line_counts(root: &Path) -> Result<BTreeMap<String, (u64, u64)>> {
    // Before the first commit there is no `HEAD`: compare with the empty tree.
    let base = match git_raw(root, &["rev-parse", "--verify", "--quiet", "HEAD"], None) {
        Ok(_) => "HEAD".to_string(),
        Err(_) => git_raw(root, &["hash-object", "-t", "tree", "--stdin"], Some(""))?.trim().to_string(),
    };
    let out = git_raw(root, &["diff", "--numstat", "-z", "--no-renames", "--relative", &base], None)?;
    Ok(out
        .split('\0')
        .filter_map(|entry| {
            let mut fields = entry.splitn(3, '\t');
            // Binary files have `-` instead of the counts.
            let added = fields.next()?.parse().unwrap_or(0);
            let removed = fields.next()?.parse().unwrap_or(0);
            Some((fields.next()?.to_string(), (added, removed)))
        })
        .collect())
}

/// Lines of an untracked file, counted as git would once added (0 for binary files).
fn untracked_lines(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    // Git stores a symlink as its target: one line.
    if meta.is_symlink() {
        return 1;
    }
    let Ok(bytes) = fs::read(path) else { return 0 };
    // Git's heuristic: a NUL byte near the start means binary.
    if bytes.iter().take(8000).any(|&b| b == 0) {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count() as u64;
    newlines + u64::from(bytes.last().is_some_and(|&b| b != b'\n'))
}

/// First sentence (or first line) of a note: a concise commit message body.
fn first_sentence(note: &str) -> &str {
    let note = note.trim();
    let line = note.split('\n').next().unwrap_or(note).trim_end();
    match line.find(". ") {
        Some(i) => &line[..=i],
        None => line,
    }
}

/// Stages `files` and commits only them (whatever else is staged stays staged).
/// Returns the short SHA of the new commit.
pub fn commit(root: &Path, cs: &Changeset, message: &str, files: &[String]) -> Result<String> {
    if cs.status != Status::Done {
        bail!("{} is {}: only completed proposals can be committed", cs.id, cs.status.label());
    }
    if message.trim().is_empty() {
        bail!("the commit message is empty");
    }
    if files.is_empty() {
        bail!("no files selected");
    }
    let dirty = dirty_files(root).ok_or_else(|| anyhow!("this project is not in a git repository"))?;
    let known: std::collections::HashSet<&str> = dirty.iter().map(|(_, p)| p.as_str()).collect();
    if let Some(f) = files.iter().find(|f| !known.contains(f.as_str())) {
        bail!("{f} has no uncommitted changes");
    }
    let mut add = vec!["add", "-A", "--"];
    add.extend(files.iter().map(String::as_str));
    git_raw(root, &add, None)?;
    let mut commit = vec!["commit", "--quiet", "-F", "-", "--"];
    commit.extend(files.iter().map(String::as_str));
    git_raw(root, &commit, Some(message))?;
    let sha = git_raw(root, &["rev-parse", "--short", "HEAD"], None)?.trim().to_string();
    // Without this, a commit that leaves out `cs-NNNN.yaml` would keep it "ready to commit".
    if let Err(e) = record_commit(root, &cs.id, &sha) {
        tracing::warn!("cannot record the commit of {}: {e:#}", cs.id);
    }
    Ok(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_added_and_removed_lines() {
        let dir = std::env::temp_dir().join(format!("pviz-numstat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| git_raw(&dir, args, None).unwrap();
        git(&["init", "--quiet"]);
        fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        git(&["add", "a.txt"]);
        // No commit yet: everything staged is added.
        assert_eq!(line_counts(&dir).unwrap()["a.txt"], (2, 0));

        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "--quiet", "-m", "a"]);
        fs::write(dir.join("a.txt"), "one\n2\nthree\n").unwrap();
        assert_eq!(line_counts(&dir).unwrap()["a.txt"], (2, 1));

        fs::write(dir.join("new.txt"), "x\ny").unwrap();
        fs::write(dir.join("bin"), b"\0\n\n").unwrap();
        assert_eq!(untracked_lines(&dir.join("new.txt")), 2);
        assert_eq!(untracked_lines(&dir.join("bin")), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
