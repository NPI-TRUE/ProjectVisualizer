//! Ideas (`.viz/ideas/`): the user's notes about possible changes of the architecture, each
//! with an optional **fork** of the architecture edited by hand (DESIGN.md §7).
//!
//! A fork stores the final state, not operations: the operations are computed when the idea
//! is implemented, as the difference between `base.yaml` (main when forked) and the fork,
//! merged on top of the current main.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::changeset::{
    self, Changeset, ComponentPatch, EdgeRef, GroupPatch, Operation, Origin, Overlay, Status,
};
use crate::model::{Architecture, Component, Edge, Group, Layout};
use crate::project::{self, Diagnostic};

pub const IDEAS_DIR: &str = "ideas";
const NOTE_FILE: &str = "note.md";
const FORK_FILE: &str = "architecture.yaml";
const BASE_FILE: &str = "base.yaml";
const LAYOUT_FILE: &str = "layout.json";
const SKETCHES_FILE: &str = "sketches.excalidraw";
const CONFLICTS_FILE: &str = "conflicts.yaml";

/// How files are written: the server records its own writes (to ignore them in the
/// watcher), the MCP server writes them directly.
pub type Writer<'a> = &'a dyn Fn(&Path, &[u8]) -> Result<()>;

/// Front matter of `note.md`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    /// `idea-NNNN`: never changes, even when the title does.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// Idea this one was duplicated from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from: Option<String>,
    /// Agent that wrote the idea (`create_idea`); absent when the user created it in the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Branch where the idea is implemented (set by `implement_idea`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Branch the idea branch was created from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Commit the idea branch started from (to tell "merged" from "no commits yet").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// Changeset created from the idea.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changeset: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Idea {
    pub dir: PathBuf,
    pub meta: Meta,
    pub note: String,
}

impl Idea {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
    pub fn has_fork(&self) -> bool {
        self.file(FORK_FILE).is_file()
    }
    pub fn folder(&self) -> String {
        self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// State of an idea, derived from its branch and changeset (§7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Draft,
    Implementing,
    Integrated,
    Abandoned,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Draft => "draft",
            State::Implementing => "implementing",
            State::Integrated => "integrated",
            State::Abandoned => "abandoned",
        }
    }
    /// The fork can no longer be edited.
    pub fn locked(self) -> bool {
        matches!(self, State::Implementing | State::Integrated)
    }
}

/// An element changed both in the fork and in main, differently. The fork's version is kept
/// until the user decides.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Conflict {
    /// `component` or `group`.
    pub kind: String,
    pub id: String,
    /// Field changed on both sides; absent when the whole element differs (e.g. removed on
    /// one side, modified on the other).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Fork's value (`null` = absent).
    pub mine: Value,
    /// Main's value (`null` = absent).
    pub theirs: Value,
}

// ---------------------------------------------------------------------------
// storage
// ---------------------------------------------------------------------------

pub fn dir(root: &Path) -> PathBuf {
    project::viz_dir(root).join(IDEAS_DIR)
}

/// Creates `.viz/ideas/`; unless ideas are tracked, a `.gitignore` with `*` keeps the whole
/// folder out of git without touching the repo's `.gitignore` (§7.1).
pub fn ensure_dir(root: &Path, track: bool) -> Result<()> {
    let d = dir(root);
    fs::create_dir_all(&d)?;
    let ignore = d.join(".gitignore");
    if !track && !ignore.exists() {
        fs::write(
            &ignore,
            "# pviz ideas are a personal notebook: not versioned (ideas.track in config.yaml)\n*\n",
        )?;
    }
    Ok(())
}

fn parse_note(text: &str) -> Result<(Meta, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or_else(|| anyhow!("missing front matter (---)"))?;
    let end = rest
        .find("\n---")
        .ok_or_else(|| anyhow!("front matter not closed (---)"))?;
    let meta: Meta = serde_yaml::from_str(&rest[..end]).context("invalid front matter")?;
    let body = rest[end + 4..].trim_start_matches(['\r']).strip_prefix('\n').unwrap_or("");
    Ok((meta, body.to_string()))
}

fn render_note(meta: &Meta, note: &str) -> Result<String> {
    let yaml = serde_yaml::to_string(meta)?;
    let mut out = format!("---\n{yaml}---\n");
    if !note.is_empty() {
        out.push_str(note);
        if !note.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out)
}

fn read_idea(dir: &Path) -> Result<Idea> {
    let text = fs::read_to_string(dir.join(NOTE_FILE)).context("cannot read note.md")?;
    let (meta, note) = parse_note(&text)?;
    Ok(Idea { dir: dir.to_path_buf(), meta, note })
}

/// All ideas sorted by id, plus the invalid ones as (source, error).
pub fn list(root: &Path) -> (Vec<Idea>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let Ok(entries) = fs::read_dir(dir(root)) else {
        return (out, errors);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.join(NOTE_FILE).is_file() {
            continue;
        }
        match read_idea(&p) {
            Ok(i) => out.push(i),
            Err(e) => errors.push((
                format!("{IDEAS_DIR}/{}/{NOTE_FILE}", entry.file_name().to_string_lossy()),
                format!("{e:#}"),
            )),
        }
    }
    out.sort_by(|a, b| a.meta.id.cmp(&b.meta.id));
    (out, errors)
}

pub fn find(root: &Path, id: &str) -> Result<Idea> {
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        bail!("invalid idea id '{id}'");
    }
    list(root)
        .0
        .into_iter()
        .find(|i| i.meta.id == id || i.folder() == id)
        .ok_or_else(|| anyhow!("idea '{id}' not found (list_ideas shows the existing ones)"))
}

fn save_note(idea: &Idea, w: Writer) -> Result<()> {
    w(&idea.file(NOTE_FILE), render_note(&idea.meta, &idea.note)?.as_bytes())
}

pub fn slug(text: &str) -> String {
    let mut s = String::new();
    for ch in text.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            s.push(ch);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "idea".into() } else { s }
}

fn next_id(root: &Path) -> String {
    let max = list(root)
        .0
        .iter()
        .filter_map(|i| i.meta.id.strip_prefix("idea-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("idea-{:04}", max + 1)
}

pub fn create(root: &Path, title: &str, track: bool, w: Writer) -> Result<Idea> {
    let title = title.trim();
    if title.is_empty() {
        bail!("the idea needs a title");
    }
    ensure_dir(root, track)?;
    let id = next_id(root);
    let idea = Idea {
        dir: dir(root).join(format!("{id}-{}", slug(title))),
        meta: Meta {
            id,
            title: title.to_string(),
            created: Some(changeset::now()),
            ..Default::default()
        },
        note: String::new(),
    };
    save_note(&idea, w)?;
    Ok(idea)
}

pub fn update_note(idea: &mut Idea, title: Option<String>, note: Option<String>, w: Writer) -> Result<()> {
    if let Some(t) = title {
        let t = t.trim();
        if t.is_empty() {
            bail!("the idea needs a title");
        }
        idea.meta.title = t.to_string();
    }
    if let Some(n) = note {
        idea.note = n;
    }
    idea.meta.updated = Some(changeset::now());
    save_note(idea, w)
}

pub fn delete(idea: &Idea) -> Result<()> {
    fs::remove_dir_all(&idea.dir).with_context(|| format!("cannot delete {}", idea.dir.display()))
}

/// An idea written by an agent: a note and, with `ops`, a fork of main with them applied.
/// The operations are checked first, so an invalid request leaves nothing on disk.
pub fn create_for_agent(
    root: &Path,
    title: &str,
    note: &str,
    ops: &[Operation],
    author: &str,
    track: bool,
    w: Writer,
) -> Result<Idea> {
    if !ops.is_empty() {
        let main = changeset::load_architecture(root)?;
        changeset::apply(&main, ops, "check").map_err(|e| anyhow!("invalid operations: {}", e.join("; ")))?;
    }
    let mut idea = create(root, title, track, w)?;
    idea.meta.author = Some(author.to_string());
    idea.note = note.to_string();
    let done = save_note(&idea, w).and_then(|_| {
        if !ops.is_empty() {
            fork(root, &idea, w)?;
            apply_to_fork(&idea, ops, w)?;
        }
        Ok(())
    });
    if let Err(e) = done {
        let _ = delete(&idea);
        return Err(e);
    }
    Ok(idea)
}

/// An agent refines an idea: title and note are replaced when given, operations are applied
/// on top of the fork (made first if the idea has none). The caller checks the idea is not
/// locked.
pub fn refine(
    root: &Path,
    idea: &mut Idea,
    title: Option<String>,
    note: Option<String>,
    ops: &[Operation],
    w: Writer,
) -> Result<()> {
    if !ops.is_empty() {
        let current = if idea.has_fork() { read_fork(idea)? } else { changeset::load_architecture(root)? };
        changeset::apply(&current, ops, "check").map_err(|e| anyhow!("invalid operations: {}", e.join("; ")))?;
        if !idea.has_fork() {
            fork(root, idea, w)?;
        }
        apply_to_fork(idea, ops, w)?;
    }
    if title.is_some() || note.is_some() || !ops.is_empty() {
        update_note(idea, title, note, w)?;
    }
    Ok(())
}

/// Copies note and fork into a new idea (`derived_from`), back to draft.
pub fn duplicate(root: &Path, idea: &Idea, track: bool, w: Writer) -> Result<Idea> {
    let mut copy = create(root, &format!("{} (copy)", idea.meta.title), track, w)?;
    copy.meta.derived_from = Some(idea.meta.id.clone());
    copy.note = idea.note.clone();
    save_note(&copy, w)?;
    for f in [FORK_FILE, BASE_FILE, LAYOUT_FILE, SKETCHES_FILE, CONFLICTS_FILE] {
        if let Ok(bytes) = fs::read(idea.file(f)) {
            w(&copy.file(f), &bytes)?;
        }
    }
    Ok(copy)
}

/// Clears branch and changeset of an abandoned idea.
pub fn back_to_draft(idea: &mut Idea, w: Writer) -> Result<()> {
    idea.meta.branch = None;
    idea.meta.base_branch = None;
    idea.meta.base_commit = None;
    idea.meta.changeset = None;
    idea.meta.updated = Some(changeset::now());
    save_note(idea, w)
}

// ---------------------------------------------------------------------------
// fork
// ---------------------------------------------------------------------------

fn yaml_header(title: &str) -> String {
    format!(
        "# yaml-language-server: $schema=../../schemas/architecture.schema.json\n\
         # Fork of the architecture for the idea \"{title}\". Edits here do not touch\n\
         # .viz/architecture.yaml.\n\n"
    )
}

fn read_arch(path: &Path) -> Result<Architecture> {
    let text = fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_yaml::from_str(&text).with_context(|| format!("invalid {}", path.display()))
}

pub fn read_fork(idea: &Idea) -> Result<Architecture> {
    read_arch(&idea.file(FORK_FILE))
}

pub fn read_base(idea: &Idea) -> Result<Architecture> {
    read_arch(&idea.file(BASE_FILE))
}

fn write_fork(idea: &Idea, arch: &Architecture, w: Writer) -> Result<()> {
    let body = serde_yaml::to_string(arch)?;
    w(&idea.file(FORK_FILE), format!("{}{body}", yaml_header(&idea.meta.title)).as_bytes())
}

fn write_base(idea: &Idea, arch: &Architecture, w: Writer) -> Result<()> {
    let body = serde_yaml::to_string(arch)?;
    w(
        &idea.file(BASE_FILE),
        format!("# Main architecture when forked (or last updated from main): do not edit.\n\n{body}").as_bytes(),
    )
}

pub fn read_conflicts(idea: &Idea) -> Vec<Conflict> {
    fs::read_to_string(idea.file(CONFLICTS_FILE))
        .ok()
        .and_then(|t| serde_yaml::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_conflicts(idea: &Idea, conflicts: &[Conflict], w: Writer) -> Result<()> {
    let p = idea.file(CONFLICTS_FILE);
    if conflicts.is_empty() {
        if p.exists() {
            fs::remove_file(&p)?;
        }
        return Ok(());
    }
    w(&p, serde_yaml::to_string(conflicts)?.as_bytes())
}

/// Copies the current main architecture (and its layout) into the idea.
pub fn fork(root: &Path, idea: &Idea, w: Writer) -> Result<()> {
    if idea.has_fork() {
        bail!("the idea already has a fork");
    }
    let main = changeset::load_architecture(root)?;
    write_base(idea, &main, w)?;
    write_fork(idea, &main, w)?;
    if let Ok(layout) = fs::read(project::viz_file(root, project::LAYOUT_FILE)) {
        w(&idea.file(LAYOUT_FILE), &layout)?;
    }
    Ok(())
}

/// Removes the fork (the note stays).
pub fn drop_fork(idea: &Idea) -> Result<()> {
    for f in [FORK_FILE, BASE_FILE, LAYOUT_FILE, SKETCHES_FILE, CONFLICTS_FILE] {
        let p = idea.file(f);
        if p.exists() {
            fs::remove_file(&p)?;
        }
    }
    Ok(())
}

/// Checks ids and references of a fork.
pub fn validate(arch: &Architecture) -> Result<()> {
    let mut errors = Vec::new();
    let mut ids = HashSet::new();
    for c in &arch.components {
        if c.id.trim().is_empty() {
            errors.push("a component has an empty id".to_string());
        }
        if !ids.insert(c.id.as_str()) {
            errors.push(format!("duplicate component id '{}'", c.id));
        }
    }
    let mut groups = HashSet::new();
    for g in &arch.groups {
        if !groups.insert(g.id.as_str()) {
            errors.push(format!("duplicate group id '{}'", g.id));
        }
    }
    for c in &arch.components {
        if let Some(g) = &c.group
            && !groups.contains(g.as_str())
        {
            errors.push(format!("component '{}' uses the unknown group '{g}'", c.id));
        }
    }
    for e in &arch.edges {
        for end in [&e.from, &e.to] {
            if !ids.contains(end.as_str()) {
                errors.push(format!("edge {} → {} uses the unknown component '{end}'", e.from, e.to));
            }
        }
    }
    if errors.is_empty() { Ok(()) } else { bail!("{}", errors.join("; ")) }
}

pub fn set_fork(idea: &Idea, arch: &Architecture, w: Writer) -> Result<()> {
    if !idea.has_fork() {
        bail!("the idea has no fork");
    }
    validate(arch)?;
    write_fork(idea, arch, w)
}

/// Applies operations to the fork (edits from the panels, drawings on the canvas).
pub fn apply_to_fork(idea: &Idea, ops: &[Operation], w: Writer) -> Result<Architecture> {
    const MARKER: &str = "\u{1}idea";
    let fork = read_fork(idea)?;
    let mut new = changeset::apply(&fork, ops, MARKER).map_err(|e| anyhow!("{}", e.join("; ")))?;
    for c in &mut new.components {
        if c.origin.as_deref() == Some(MARKER) {
            c.origin = None;
        }
    }
    set_fork(idea, &new, w)?;
    Ok(new)
}

/// Three-way merge of main's changes since the fork into the fork (§7.5). Conflicting
/// elements keep the fork's version and are stored for the user to review.
pub fn update_from_main(root: &Path, idea: &Idea, w: Writer) -> Result<Vec<Conflict>> {
    let main = changeset::load_architecture(root)?;
    let (merged, conflicts) = merge(&read_base(idea)?, &read_fork(idea)?, &main);
    write_fork(idea, &merged, w)?;
    write_base(idea, &main, w)?;
    let mut all = read_conflicts(idea);
    // A newer conflict on the same element replaces the old one.
    all.retain(|c| !conflicts.iter().any(|n| n.kind == c.kind && n.id == c.id && n.field == c.field));
    all.extend(conflicts.iter().cloned());
    write_conflicts(idea, &all, w)?;
    Ok(conflicts)
}

/// "Keep mine" (`take_theirs = false`) or "Take main's" for a stored conflict.
pub fn resolve(idea: &Idea, index: usize, take_theirs: bool, w: Writer) -> Result<()> {
    let mut all = read_conflicts(idea);
    if index >= all.len() {
        bail!("no conflict #{index}");
    }
    let c = all.remove(index);
    if take_theirs {
        let mut fork = to_value(&read_fork(idea)?);
        let list_key = if c.kind == "group" { "groups" } else { "components" };
        let list = fork[list_key].as_array_mut().ok_or_else(|| anyhow!("invalid fork"))?;
        let pos = list.iter().position(|e| e["id"] == Value::String(c.id.clone()));
        match (&c.field, pos) {
            (Some(field), Some(i)) => {
                let obj = list[i].as_object_mut().ok_or_else(|| anyhow!("invalid fork"))?;
                if c.theirs.is_null() {
                    obj.remove(field);
                } else {
                    obj.insert(field.clone(), c.theirs.clone());
                }
            }
            (Some(_), None) => {}
            (None, Some(i)) => {
                if c.theirs.is_null() {
                    list.remove(i);
                } else {
                    list[i] = c.theirs.clone();
                }
            }
            (None, None) => {
                if !c.theirs.is_null() {
                    list.push(c.theirs.clone());
                }
            }
        }
        let mut arch: Architecture = serde_json::from_value(fork)?;
        drop_dangling(&mut arch);
        set_fork(idea, &arch, w)?;
    }
    write_conflicts(idea, &all, w)
}

// ---------------------------------------------------------------------------
// diff and merge
// ---------------------------------------------------------------------------

fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn text_patch(from: &Option<String>, to: &Option<String>) -> Option<String> {
    (from != to).then(|| to.clone().unwrap_or_default())
}

fn component_patch(from: &Component, to: &Component) -> Option<ComponentPatch> {
    let p = ComponentPatch {
        label: text_patch(&from.label, &to.label),
        kind: text_patch(&from.kind, &to.kind),
        group: text_patch(&from.group, &to.group),
        description: text_patch(&from.description, &to.description),
        files: (to_value(&from.files) != to_value(&to.files)).then(|| to.files.clone()),
        runs: text_patch(&from.runs, &to.runs),
        metrics: (from.metrics != to.metrics).then(|| to.metrics.clone()),
    };
    (!p.fields().is_empty()).then_some(p)
}

/// Operations that turn `from` into `to`, in an order `changeset::apply` accepts.
pub fn diff(from: &Architecture, to: &Architecture) -> Vec<Operation> {
    let mut ops = Vec::new();
    let from_groups: BTreeMap<&str, &Group> = from.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let to_groups: BTreeMap<&str, &Group> = to.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let from_comps: BTreeMap<&str, &Component> = from.components.iter().map(|c| (c.id.as_str(), c)).collect();
    let to_comps: BTreeMap<&str, &Component> = to.components.iter().map(|c| (c.id.as_str(), c)).collect();

    for g in &to.groups {
        match from_groups.get(g.id.as_str()) {
            None => ops.push(Operation::AddGroup { group: g.clone() }),
            Some(old) if old.label != g.label => ops.push(Operation::ModifyGroup {
                id: g.id.clone(),
                set: GroupPatch { label: Some(g.label.clone().unwrap_or_default()) },
            }),
            _ => {}
        }
    }
    for c in &to.components {
        match from_comps.get(c.id.as_str()) {
            None => {
                let mut c = c.clone();
                c.origin = None;
                ops.push(Operation::AddComponent { component: c });
            }
            Some(old) => {
                if let Some(set) = component_patch(old, c) {
                    ops.push(Operation::ModifyComponent { id: c.id.clone(), set });
                }
            }
        }
    }

    // Edges per (from, to) pair: remove_edge drops every edge of the pair, so a pair whose
    // edges differ is removed and re-added.
    let pairs = |a: &Architecture| {
        let mut m: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for e in &a.edges {
            m.entry((e.from.clone(), e.to.clone()))
                .or_default()
                .push(to_value(e).to_string());
        }
        for v in m.values_mut() {
            v.sort();
        }
        m
    };
    let (old_pairs, new_pairs) = (pairs(from), pairs(to));
    let mut changed: Vec<(String, String)> = Vec::new();
    for (k, v) in &old_pairs {
        if new_pairs.get(k) != Some(v) {
            changed.push(k.clone());
        }
    }
    for k in new_pairs.keys() {
        if !old_pairs.contains_key(k) {
            changed.push(k.clone());
        }
    }
    let changed: HashSet<(String, String)> = changed.into_iter().collect();
    for (f, t) in old_pairs.keys().filter(|k| changed.contains(*k)) {
        // Edges of removed components go away with them.
        if to_comps.contains_key(f.as_str()) && to_comps.contains_key(t.as_str()) {
            ops.push(Operation::RemoveEdge { edge: EdgeRef { from: f.clone(), to: t.clone() } });
        }
    }
    for e in &to.edges {
        if changed.contains(&(e.from.clone(), e.to.clone())) {
            ops.push(Operation::AddEdge { edge: e.clone() });
        }
    }

    for c in &from.components {
        if !to_comps.contains_key(c.id.as_str()) {
            ops.push(Operation::RemoveComponent { id: c.id.clone() });
        }
    }
    for g in &from.groups {
        if !to_groups.contains_key(g.id.as_str()) {
            ops.push(Operation::RemoveGroup { id: g.id.clone() });
        }
    }
    ops
}

/// Three-way choice: what changed on one side only wins; `None` = conflict.
fn pick<T: PartialEq + Clone>(base: &T, mine: &T, theirs: &T) -> Option<T> {
    if mine == base || mine == theirs {
        Some(theirs.clone())
    } else if theirs == base {
        Some(mine.clone())
    } else {
        None
    }
}

/// Merges lists of elements keyed by `id`; when the element exists on all sides the merge
/// is done field by field.
fn merge_keyed(kind: &str, base: &Value, mine: &Value, theirs: &Value, conflicts: &mut Vec<Conflict>) -> Vec<Value> {
    let index = |v: &Value| -> BTreeMap<String, Value> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| Some((e["id"].as_str()?.to_string(), e.clone())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (b, m, t) = (index(base), index(mine), index(theirs));
    let order = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| a.iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    let mut ids = order(mine);
    for id in order(theirs) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    for id in order(base) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }

    let mut out = Vec::new();
    for id in ids {
        let (bv, mv, tv) = (b.get(&id), m.get(&id), t.get(&id));
        let value = match (bv, mv, tv) {
            (Some(Value::Object(bo)), Some(Value::Object(mo)), Some(Value::Object(to))) => {
                let mut keys: Vec<&String> = mo.keys().collect();
                for k in to.keys().chain(bo.keys()) {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
                let mut obj = serde_json::Map::new();
                for k in keys {
                    let (fb, fm, ft) = (bo.get(k).cloned(), mo.get(k).cloned(), to.get(k).cloned());
                    let v = pick(&fb, &fm, &ft).unwrap_or_else(|| {
                        conflicts.push(Conflict {
                            kind: kind.into(),
                            id: id.clone(),
                            field: Some(k.clone()),
                            mine: fm.clone().unwrap_or(Value::Null),
                            theirs: ft.clone().unwrap_or(Value::Null),
                        });
                        fm.clone()
                    });
                    if let Some(v) = v {
                        obj.insert(k.clone(), v);
                    }
                }
                Some(Value::Object(obj))
            }
            _ => {
                let (bv, mv, tv) = (bv.cloned(), mv.cloned(), tv.cloned());
                pick(&bv, &mv, &tv).unwrap_or_else(|| {
                    conflicts.push(Conflict {
                        kind: kind.into(),
                        id: id.clone(),
                        field: None,
                        mine: mv.clone().unwrap_or(Value::Null),
                        theirs: tv.clone().unwrap_or(Value::Null),
                    });
                    mv.clone()
                })
            }
        };
        if let Some(v) = value {
            out.push(v);
        }
    }
    out
}

/// Drops edges whose ends no longer exist and group references to missing groups.
fn drop_dangling(arch: &mut Architecture) {
    let ids: HashSet<String> = arch.components.iter().map(|c| c.id.clone()).collect();
    arch.edges.retain(|e| ids.contains(&e.from) && ids.contains(&e.to));
    let groups: HashSet<String> = arch.groups.iter().map(|g| g.id.clone()).collect();
    for c in &mut arch.components {
        if c.group.as_ref().is_some_and(|g| !groups.contains(g)) {
            c.group = None;
        }
    }
}

/// Three-way merge: `base` is the common ancestor, `mine` the fork, `theirs` the current
/// main. Edges are a set (no conflicts possible).
pub fn merge(base: &Architecture, mine: &Architecture, theirs: &Architecture) -> (Architecture, Vec<Conflict>) {
    let (b, m, t) = (to_value(base), to_value(mine), to_value(theirs));
    let mut conflicts = Vec::new();
    let components = merge_keyed("component", &b["components"], &m["components"], &t["components"], &mut conflicts);
    let groups = merge_keyed("group", &b["groups"], &m["groups"], &t["groups"], &mut conflicts);

    let key = |e: &Edge| to_value(e).to_string();
    let set = |a: &Architecture| a.edges.iter().map(key).collect::<HashSet<_>>();
    let (bs, ms, ts) = (set(base), set(mine), set(theirs));
    let mut edges: Vec<Edge> = Vec::new();
    let mut seen = HashSet::new();
    for e in mine.edges.iter().chain(theirs.edges.iter()) {
        let k = key(e);
        if !seen.insert(k.clone()) {
            continue;
        }
        let keep = pick(&bs.contains(&k), &ms.contains(&k), &ts.contains(&k)).unwrap_or(true);
        if keep {
            edges.push(e.clone());
        }
    }

    let mut arch = Architecture {
        components: components.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        edges,
        groups: groups.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
    };
    drop_dangling(&mut arch);
    (arch, conflicts)
}

/// What implementing the idea would change in the current main: the fork's changes merged
/// on top of main. Errors if the merge has conflicts or there are unresolved ones.
pub fn pending_operations(root: &Path, idea: &Idea) -> Result<Vec<Operation>> {
    if !idea.has_fork() {
        return Ok(Vec::new());
    }
    let stored = read_conflicts(idea);
    if !stored.is_empty() {
        bail!(
            "the idea has {} unresolved conflict(s) with main: the user must resolve them in the \
             Ideas panel of the pviz UI",
            stored.len()
        );
    }
    let main = changeset::load_architecture(root)?;
    let (merged, conflicts) = merge(&read_base(idea)?, &read_fork(idea)?, &main);
    if !conflicts.is_empty() {
        bail!(
            "main changed since the fork and {} element(s) changed on both sides ({}): the user \
             must click \"Update from main\" in the Ideas panel of the pviz UI and resolve them",
            conflicts.len(),
            conflicts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(diff(&main, &merged))
}

// ---------------------------------------------------------------------------
// git and state
// ---------------------------------------------------------------------------

/// Runs git in the root; stdout (trimmed) if it succeeded.
pub fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Current branch, `None` on a detached HEAD or outside a git repo.
pub fn current_branch(root: &Path) -> Option<String> {
    git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

fn branch_tip(root: &Path, branch: &str) -> Option<String> {
    git(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}^{{commit}}")])
}

/// State derived from the changeset (if visible in the working tree) and from git (§7.2).
pub fn state(root: &Path, meta: &Meta, changesets: &[Changeset], branch_now: Option<&str>) -> (State, Option<Status>) {
    let Some(cs_id) = &meta.changeset else {
        return (State::Draft, None);
    };
    let on_idea_branch = meta.branch.is_some() && meta.branch.as_deref() == branch_now;
    if let Some(cs) = changesets.iter().find(|c| &c.id == cs_id && c.idea.as_deref() == Some(&meta.id)) {
        let state = match cs.status {
            Status::Rejected => State::Abandoned,
            // Done on the idea branch: implemented, waiting to be merged.
            Status::Done if on_idea_branch => State::Implementing,
            Status::Done => State::Integrated,
            _ => State::Implementing,
        };
        return (state, Some(cs.status));
    }
    let Some(branch) = &meta.branch else {
        return (State::Abandoned, None);
    };
    match branch_tip(root, branch) {
        None => (State::Abandoned, None),
        Some(tip) => {
            let merged = meta.base_commit.as_deref() != Some(tip.as_str())
                && meta.base_branch.as_deref().is_some_and(|base| {
                    Command::new("git")
                        .arg("-C")
                        .arg(root)
                        .args(["merge-base", "--is-ancestor", &tip, &format!("refs/heads/{base}")])
                        .status()
                        .is_ok_and(|s| s.success())
                });
            (if merged { State::Integrated } else { State::Implementing }, None)
        }
    }
}

// ---------------------------------------------------------------------------
// implementing
// ---------------------------------------------------------------------------

pub struct Implementation {
    pub branch: String,
    pub base_branch: String,
    pub changeset: Changeset,
}

/// Creates the idea branch (switching to it) and a `draft` changeset with origin `idea`.
pub fn implement(root: &Path, idea: &mut Idea, author: &str, w: Writer) -> Result<Implementation> {
    let (changesets, _) = changeset::load_all(root);
    let branch_now = current_branch(root);
    let (state, _) = state(root, &idea.meta, &changesets, branch_now.as_deref());
    if matches!(state, State::Implementing | State::Integrated) {
        bail!(
            "{} is already {} (branch {}, changeset {})",
            idea.meta.id,
            state.label(),
            idea.meta.branch.as_deref().unwrap_or("-"),
            idea.meta.changeset.as_deref().unwrap_or("-")
        );
    }
    let operations = pending_operations(root, idea)?;
    if !operations.is_empty() {
        let main = changeset::load_architecture(root)?;
        changeset::apply(&main, &operations, "check")
            .map_err(|e| anyhow!("the idea's changes do not apply to main: {}", e.join("; ")))?;
    }

    let base_branch = branch_now.ok_or_else(|| {
        anyhow!("HEAD is detached (or this is not a git repo): switch to a branch first")
    })?;
    let dirty = git(root, &["status", "--porcelain"]).ok_or_else(|| anyhow!("git status failed"))?;
    if !dirty.is_empty() {
        let files: Vec<&str> = dirty.lines().take(8).collect();
        bail!(
            "the working tree has uncommitted changes: commit or stash them first (ask the user), \
             then call implement_idea again.\n{}",
            files.join("\n")
        );
    }
    let branch = format!("idea/{}", slug(&idea.meta.title));
    if branch_tip(root, &branch).is_some() {
        bail!("the branch '{branch}' already exists: ask the user whether to delete it or rename the idea");
    }
    let base_commit = git(root, &["rev-parse", "HEAD"]).ok_or_else(|| anyhow!("git rev-parse HEAD failed"))?;
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["checkout", "-b", &branch])
        .output()
        .context("cannot run git")?;
    if !out.status.success() {
        bail!("git checkout -b {branch} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }

    let note = if idea.note.trim().is_empty() {
        format!("From the user's idea {}.", idea.meta.id)
    } else {
        format!("From the user's idea {}:\n\n{}", idea.meta.id, idea.note.trim())
    };
    let cs = Changeset {
        id: changeset::next_id(root),
        title: idea.meta.title.clone(),
        note: Some(note),
        origin: Origin::Idea,
        author: Some(author.to_string()),
        status: Status::Draft,
        created: Some(changeset::now()),
        updated: None,
        review: None,
        operations,
        sketch: None,
        idea: Some(idea.meta.id.clone()),
        baseline: None,
    };
    changeset::save(root, &cs)?;

    idea.meta.branch = Some(branch.clone());
    idea.meta.base_branch = Some(base_branch.clone());
    idea.meta.base_commit = Some(base_commit);
    idea.meta.changeset = Some(cs.id.clone());
    idea.meta.updated = Some(changeset::now());
    save_note(idea, w)?;
    Ok(Implementation { branch, base_branch, changeset: cs })
}

/// "Promote to proposal": a `draft` changeset on the current branch, without a branch.
pub fn promote(root: &Path, idea: &mut Idea, w: Writer) -> Result<Changeset> {
    let (changesets, _) = changeset::load_all(root);
    let (state, _) = state(root, &idea.meta, &changesets, current_branch(root).as_deref());
    if matches!(state, State::Implementing | State::Integrated) {
        bail!("the idea is already {}", state.label());
    }
    let operations = pending_operations(root, idea)?;
    if operations.is_empty() {
        bail!("the fork has no changes to propose");
    }
    let cs = Changeset {
        id: changeset::next_id(root),
        title: idea.meta.title.clone(),
        note: (!idea.note.trim().is_empty()).then(|| idea.note.trim().to_string()),
        origin: Origin::Idea,
        author: Some("user".into()),
        status: Status::Draft,
        created: Some(changeset::now()),
        updated: None,
        review: None,
        operations,
        sketch: None,
        idea: Some(idea.meta.id.clone()),
        baseline: None,
    };
    w(&changeset::path(root, &cs.id), serde_yaml::to_string(&cs)?.as_bytes())?;
    idea.meta.branch = None;
    idea.meta.base_branch = None;
    idea.meta.base_commit = None;
    idea.meta.changeset = Some(cs.id.clone());
    idea.meta.updated = Some(changeset::now());
    save_note(idea, w)?;
    Ok(cs)
}

// ---------------------------------------------------------------------------
// view for the UI
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct IdeaView {
    #[serde(flatten)]
    pub meta: Meta,
    pub folder: String,
    pub note: String,
    pub state: State,
    /// Status of the idea's changeset, when visible in the working tree.
    pub changeset_status: Option<Status>,
    pub fork: Option<ForkView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ForkView {
    pub architecture: Architecture,
    /// Text of the fork file, for the YAML tab.
    pub yaml: String,
    /// The fork with the user's changes (base → fork) marked, for the diagram.
    pub view: Overlay,
    /// The user's changes: diff(base, fork).
    pub changes: Vec<Operation>,
    /// Number of changes of main since the fork (0 = up to date).
    pub behind: usize,
    /// Elements changed on both sides if main were merged now.
    pub merge_conflicts: usize,
    /// Conflicts of the last "Update from main" still to review.
    pub conflicts: Vec<Conflict>,
    pub layout: Layout,
    pub sketches: Value,
}

/// Loads every idea for the snapshot; invalid ones become diagnostics.
pub fn views(
    root: &Path,
    main: &Architecture,
    changesets: &[Changeset],
    branch_now: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<IdeaView> {
    let (ideas, errors) = list(root);
    for (source, e) in errors {
        diagnostics.push(Diagnostic { level: project::Level::Error, source, message: e });
    }
    let mut out = Vec::new();
    for idea in ideas {
        let (state, changeset_status) = state(root, &idea.meta, changesets, branch_now);
        let fork = if idea.has_fork() {
            match fork_view(&idea, main) {
                Ok(f) => Some(f),
                Err(e) => {
                    diagnostics.push(Diagnostic {
                        level: project::Level::Error,
                        source: format!("{IDEAS_DIR}/{}/{FORK_FILE}", idea.folder()),
                        message: format!("{e:#}"),
                    });
                    None
                }
            }
        } else {
            None
        };
        out.push(IdeaView {
            folder: idea.folder(),
            note: idea.note,
            meta: idea.meta,
            state,
            changeset_status,
            fork,
        });
    }
    out
}

fn fork_view(idea: &Idea, main: &Architecture) -> Result<ForkView> {
    let yaml = fs::read_to_string(idea.file(FORK_FILE))?;
    let architecture: Architecture = serde_yaml::from_str(&yaml).context("invalid YAML")?;
    let base = read_base(idea).unwrap_or_else(|_| architecture.clone());
    let changes = diff(&base, &architecture);
    let fake = Changeset {
        id: idea.meta.id.clone(),
        title: idea.meta.title.clone(),
        note: None,
        origin: Origin::Idea,
        author: None,
        status: Status::Draft,
        created: None,
        updated: None,
        review: None,
        operations: changes.clone(),
        sketch: None,
        idea: Some(idea.meta.id.clone()),
        baseline: None,
    };
    let (view, _) = changeset::overlay(&base, &[fake]);
    let up_to_date = to_value(&base) == to_value(main);
    let (behind, merge_conflicts) = if up_to_date {
        (0, 0)
    } else {
        let behind = diff(&base, main).len();
        let (_, conflicts) = merge(&base, &architecture, main);
        (behind, conflicts.len())
    };
    let layout = fs::read_to_string(idea.file(LAYOUT_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let sketches = fs::read_to_string(idea.file(SKETCHES_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(project::empty_sketches);
    Ok(ForkView {
        architecture,
        yaml,
        view,
        changes,
        behind,
        merge_conflicts,
        conflicts: read_conflicts(idea),
        layout,
        sketches,
    })
}

pub fn layout_path(idea: &Idea) -> PathBuf {
    idea.file(LAYOUT_FILE)
}

pub fn sketches_path(idea: &Idea) -> PathBuf {
    idea.file(SKETCHES_FILE)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn arch(yaml: &str) -> Architecture {
        serde_yaml::from_str(yaml).unwrap()
    }

    const BASE: &str = "
components:
  - { id: a, label: A, group: g }
  - { id: b, label: B, description: old }
  - { id: c, label: C }
edges:
  - { from: a, to: b, label: x }
  - { from: b, to: c }
groups:
  - { id: g, label: G }
";

    #[test]
    fn diff_roundtrips() {
        let base = arch(BASE);
        let fork = arch(
            "
components:
  - { id: a, label: A2 }
  - { id: b, label: B }
  - { id: d, label: D, group: h }
edges:
  - { from: a, to: b, label: y }
  - { from: d, to: a }
groups:
  - { id: g, label: G renamed }
  - { id: h }
",
        );
        let ops = diff(&base, &fork);
        let applied = changeset::apply(&base, &ops, "x").unwrap();
        assert!(diff(&applied, &fork).is_empty(), "{:?}", diff(&applied, &fork));
        assert!(applied.components.iter().find(|c| c.id == "a").unwrap().group.is_none());
        assert!(applied.components.iter().find(|c| c.id == "b").unwrap().description.is_none());
    }

    #[test]
    fn merge_takes_one_sided_changes_and_flags_conflicts() {
        let base = arch(BASE);
        let mine = arch(
            "
components:
  - { id: a, label: Mine, group: g }
  - { id: b, label: B, description: old }
  - { id: c, label: C }
  - { id: n, label: New }
edges:
  - { from: a, to: b, label: x }
  - { from: b, to: c }
  - { from: n, to: c }
groups:
  - { id: g, label: G }
",
        );
        let theirs = arch(
            "
components:
  - { id: a, label: Theirs, group: g }
  - { id: b, label: B, description: new }
edges:
  - { from: a, to: b, label: x }
groups:
  - { id: g, label: G }
",
        );
        let (merged, conflicts) = merge(&base, &mine, &theirs);
        let get = |id: &str| merged.components.iter().find(|c| c.id == id);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].id, "a");
        assert_eq!(conflicts[0].field.as_deref(), Some("label"));
        assert_eq!(get("a").unwrap().label.as_deref(), Some("Mine"));
        assert_eq!(get("b").unwrap().description.as_deref(), Some("new"));
        assert!(get("c").is_none(), "removed in main");
        assert!(get("n").is_some(), "added in the fork");
        // n → c dropped with c; b → c removed in main.
        assert_eq!(merged.edges.len(), 1);
    }

    #[test]
    fn note_roundtrip() {
        let meta = Meta { id: "idea-0001".into(), title: "T".into(), ..Default::default() };
        let text = render_note(&meta, "Hello\n---\nworld").unwrap();
        let (m, body) = parse_note(&text).unwrap();
        assert_eq!(m.id, "idea-0001");
        assert_eq!(body, "Hello\n---\nworld\n");
    }
}
