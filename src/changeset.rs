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
