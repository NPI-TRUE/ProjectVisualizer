//! Data model of the files stored in `.viz/`.
//!
//! These types are the contract between pviz, the agents and the user: they are
//! (de)serialized from YAML/JSON and exported as JSON Schema (`pviz schema`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// config.yaml
// ---------------------------------------------------------------------------

/// Project-level settings (`.viz/config.yaml`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Config {
    /// Human readable project name, shown in the UI.
    pub project: String,

    /// When proposed changes must be approved by the user before being implemented.
    #[serde(default)]
    pub approval: ApprovalMode,

    /// Agents configured for this project (e.g. `claude-code`, `codex`, `antigravity`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,

    #[serde(default)]
    pub ui: UiConfig,

    #[serde(default)]
    pub check: CheckConfig,

    #[serde(default)]
    pub ideas: IdeasConfig,

    /// Where experiment results come from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<RunSource>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalMode {
    /// Every changeset must be approved in the UI before implementation.
    #[default]
    Always,
    /// The agent may proceed immediately; the proposal stays reviewable.
    Optional,
    /// Schema and code are updated directly (tracking only).
    Never,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct UiConfig {
    /// Start the UI automatically when an agent launches `pviz mcp`.
    #[serde(default)]
    pub autostart: bool,

    /// Command used to open files, e.g. `code -g {path}:{line}`.
    /// `{path}` is absolute, `{line}` defaults to 1. If unset pviz uses
    /// `$PVIZ_EDITOR`, then `code`, then the system opener.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,

    /// Distance between boxes in the automatic layout (1 = default, 1.5 = more room).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f64>,

    /// When edge labels are shown. Hidden labels appear on the edges of the box under the
    /// pointer (or selected) and on the edge under the pointer, and take no room in the layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_labels: Option<EdgeLabels>,

    /// Visual style per component `kind`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, KindStyle>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EdgeLabels {
    /// Always shown, up to 12 edges on screen; above that, only in focus.
    #[default]
    Auto,
    /// Always shown.
    Always,
    /// Only in focus.
    Focus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct KindStyle {
    /// Background color (any CSS color, e.g. `#ffec99`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Shape used to draw components of this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Rectangle,
    Ellipse,
    Diamond,
}

/// The user's ideas (`.viz/ideas/`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct IdeasConfig {
    /// Version the ideas with git (default: they are a personal notebook, ignored by git, so
    /// they stay the same when switching branch).
    #[serde(default)]
    pub track: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CheckConfig {
    /// Glob patterns of files that don't need to belong to any component.
    /// Patterns without `/` match at any depth (like `.gitignore`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
    /// Extra glob patterns of files that must belong to a component. By default only
    /// source code files are checked (not docs, configs or data).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RunSource {
    /// Adapter: `wandb-local`, `wandb-api`, `pviz-jsonl`, `csv`, ...
    pub format: String,
    /// Adapter specific options (e.g. `path`, `entity`, `project`).
    #[serde(flatten)]
    pub options: BTreeMap<String, serde_json::Value>,
}

// ---------------------------------------------------------------------------
// architecture.yaml
// ---------------------------------------------------------------------------

/// The implemented architecture of the project (`.viz/architecture.yaml`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Architecture {
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub groups: Vec<Group>,
}

/// A box in the diagram.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Component {
    /// Stable identifier (snake_case recommended). Referenced by edges and changesets.
    pub id: String,
    /// Text shown in the box. Defaults to the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Free-form category: module, dataset, model, experiment, service, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Id of the group this component visually belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Files implementing this component: paths, globs, or `{path, symbol}`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileRef>,
    /// Glob matching the runs of this experiment (for `kind: experiment`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<String>,
    /// Metrics to show for the linked runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub metrics: Vec<String>,
    /// Changeset that introduced this component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}


/// Reference to source code: a path/glob, or a path plus a symbol (function, class...).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FileRef {
    Path(String),
    Symbol {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
    },
}

impl FileRef {
    pub fn path(&self) -> &str {
        match self {
            FileRef::Path(p) => p,
            FileRef::Symbol { path, .. } => path,
        }
    }
    pub fn symbol(&self) -> Option<&str> {
        match self {
            FileRef::Path(_) => None,
            FileRef::Symbol { symbol, .. } => symbol.as_deref(),
        }
    }
}

/// An arrow between two components.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A visual container around several components.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Group {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

// ---------------------------------------------------------------------------
// layout.json
// ---------------------------------------------------------------------------

/// Manual positions of nodes moved by the user (`.viz/layout.json`). Managed by the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Layout {
    /// Keyed by component id, or `group:<id>` for a collapsed group.
    #[serde(default)]
    pub nodes: BTreeMap<String, NodePosition>,
    /// Ids of the groups collapsed into a single box.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}
