// Types mirroring the Rust `Snapshot` (src/project.rs) and HTTP helpers.

export type FileRef = string | { path: string; symbol?: string };

export interface Component {
  id: string;
  label?: string;
  kind?: string;
  group?: string;
  description?: string;
  files?: FileRef[];
  runs?: string;
  metrics?: string[];
  origin?: string;
}

export interface Edge {
  from: string;
  to: string;
  label?: string;
}

export interface Group {
  id: string;
  label?: string;
}

export interface Architecture {
  components: Component[];
  edges: Edge[];
  groups: Group[];
}

export type Shape = "rectangle" | "ellipse" | "diamond";

export interface Config {
  project: string;
  approval: "always" | "optional" | "never";
  agents?: string[];
  ui: {
    autostart: boolean;
    editor?: string;
    kinds?: Record<string, { color?: string; shape?: Shape }>;
    spacing?: number;
    edge_labels?: "auto" | "always" | "focus";
  };
}

export interface Layout {
  /** Keyed by component id, or `group:<id>` for a collapsed group. */
  nodes: Record<string, { x: number; y: number }>;
  /** Ids of the groups collapsed into a single box. */
  collapsed?: string[];
}

export interface ResolvedFile {
  pattern: string;
  symbol: string | null;
  matches: string[];
  /** Where `symbol` is defined, if found. */
  location: { path: string; line: number; end_line: number } | null;
}

export interface SymbolInfo {
  name: string;
  kind: string;
  parent?: string;
  line: number;
  end_line: number;
}

export interface Diagnostic {
  level: "error" | "warning";
  source: string;
  message: string;
}

export type ChangesetStatus = "draft" | "pending" | "approved" | "in_progress" | "done" | "rejected";

export type Operation =
  | { op: "add_component"; component: Component }
  | { op: "modify_component"; id: string; set: Partial<Omit<Component, "id">> }
  | { op: "remove_component"; id: string }
  | { op: "add_edge"; edge: Edge }
  | { op: "remove_edge"; edge: { from: string; to: string } }
  | { op: "add_group"; group: Group }
  | { op: "modify_group"; id: string; set: { label?: string } }
  | { op: "remove_group"; id: string };

export interface Changeset {
  id: string;
  title: string;
  note?: string;
  origin: "chat" | "canvas" | "idea";
  /** Proposals created from an idea: its id. */
  idea?: string;
  author?: string;
  status: ChangesetStatus;
  created?: string;
  updated?: string;
  review?: { decision: "approve" | "reject"; note?: string; at?: string };
  operations: Operation[];
  /** Canvas proposals: the elements drawn by the user. */
  sketch?: unknown[];
}

export type CommitState = { state: "uncommitted" } | { state: "committed"; sha: string };

/** A file the commit of a completed changeset may include. */
export interface CommitFile {
  path: string;
  /** git status porcelain code: " M", "A ", "??", " D"... */
  code: string;
  /** Pre-selected in the dialog. */
  selected: boolean;
  /** Already modified, with this same content, when the implementation started. */
  before: boolean;
  /** Lines added and removed with respect to HEAD (both 0 for binary files). */
  added: number;
  removed: number;
}

export interface CommitPlan {
  message: string;
  files: CommitFile[];
  /** No baseline recorded: every changed file is pre-selected. */
  no_baseline: boolean;
  /** `.viz/` is not versioned in this repo: its files are not pre-selected. */
  viz_unversioned: boolean;
}

export interface Mark {
  state: "added" | "modified" | "removed";
  changeset: string;
  status: ChangesetStatus;
  fields?: string[];
}

/** Architecture with the open changesets applied, plus diff marks. */
export interface Overlay {
  architecture: Architecture;
  components: Record<string, Mark>;
  /** Keyed by `from->to`. */
  edges: Record<string, Mark>;
  groups: Record<string, Mark>;
}

export const edgeKey = (from: string, to: string) => `${from}->${to}`;

export type IdeaState = "draft" | "implementing" | "integrated" | "abandoned";

/** An element changed both in the fork and in main. */
export interface Conflict {
  kind: "component" | "group";
  id: string;
  field?: string;
  /** Fork's value (null = absent). */
  mine: unknown;
  /** Main's value (null = absent). */
  theirs: unknown;
}

export interface Fork {
  architecture: Architecture;
  /** Text of the fork file. */
  yaml: string;
  /** The fork with the user's changes marked. */
  view: Overlay;
  /** diff(base, fork). */
  changes: Operation[];
  /** Changes of main since the fork. */
  behind: number;
  /** Elements changed on both sides if main were merged now. */
  merge_conflicts: number;
  /** Conflicts of the last "Update from main" still to review. */
  conflicts: Conflict[];
  layout: Layout;
  sketches: { elements?: unknown[]; files?: Record<string, unknown> };
}

export interface Idea {
  id: string;
  title: string;
  created?: string;
  updated?: string;
  derived_from?: string;
  /** Agent that wrote it (create_idea); absent when created in the UI. */
  author?: string;
  branch?: string;
  base_branch?: string;
  changeset?: string;
  folder: string;
  note: string;
  state: IdeaState;
  changeset_status: ChangesetStatus | null;
  fork: Fork | null;
}

export interface Snapshot {
  initialized: boolean;
  root: string;
  name: string;
  config: Config | null;
  architecture: Architecture;
  layout: Layout;
  sketches: { elements?: unknown[]; files?: Record<string, unknown> };
  files: Record<string, ResolvedFile[]>;
  /** Source files that belong to no component. */
  orphans: string[];
  diagnostics: Diagnostic[];
  changesets: Changeset[];
  /** Git commit state of the completed changesets, keyed by id (absent: not a git repo or ignored). */
  commits: Record<string, CommitState>;
  view: Overlay;
  ideas: Idea[];
  /** Current git branch (null: detached HEAD or not a git repo). */
  branch: string | null;
}

export type ChangedPart =
  | "all"
  | "config"
  | "architecture"
  | "layout"
  | "sketches"
  | "changesets"
  | "files"
  | "ideas"
  | "git";

export interface ProjectMessage {
  type: "project";
  changed: ChangedPart[];
  project: Snapshot;
}

/** A file of the repo changed on disk. */
export interface Activity {
  path: string;
  kind: "created" | "modified" | "deleted";
  /** Components (including proposed ones) the file belongs to. */
  components: string[];
  at: string;
}

export interface ActivityMessage {
  type: "activity";
  events: Activity[];
  /** True for the backlog sent on connection (not live). */
  history: boolean;
}

export type ServerMessage = ProjectMessage | ActivityMessage;

async function request<T>(method: string, url: string, body?: unknown): Promise<T> {
  const res = await fetch(url, {
    method,
    headers: body !== undefined ? { "Content-Type": "application/json" } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      msg = (await res.json()).error ?? msg;
    } catch {
      /* not json */
    }
    throw new Error(msg);
  }
  return res.status === 204 ? (undefined as T) : res.json();
}

/** A run of an experiment (see src/runs.rs). */
export interface RunSummary {
  id: string;
  name?: string;
  format: string;
  path: string;
  experiment?: string;
  status?: string;
  started?: string;
  updated?: string;
  config?: unknown;
  metrics: string[];
  rows: number;
  last_step?: number;
  last: Record<string, number>;
  components: string[];
}

/** Metric history in columns: row i is (step[i], ts[i], metrics[k][i]...). */
export interface Series {
  step: number[];
  ts: (number | null)[];
  metrics: Record<string, (number | null)[]>;
}

export const api = {
  runs: (component?: string) =>
    request<{ runs: RunSummary[]; warnings: string[] }>(
      "GET",
      `/api/runs${component ? `?component=${encodeURIComponent(component)}` : ""}`,
    ),
  runMetrics: (id: string, keys: string[], maxPoints?: number) => {
    const q = new URLSearchParams();
    if (keys.length > 0) q.set("keys", keys.join(","));
    if (maxPoints) q.set("max_points", String(maxPoints));
    return request<{ run: RunSummary; series: Series }>(
      "GET",
      `/api/runs/${encodeURIComponent(id)}/metrics?${q}`,
    );
  },
  init: () => request<Snapshot>("POST", "/api/init"),
  saveLayout: (layout: Layout) => request<void>("PUT", "/api/layout", layout),
  saveSketches: (sketches: unknown) => request<void>("PUT", "/api/sketches", sketches),
  file: (path: string) =>
    request<{ path: string; content: string | null; size: number; note?: string }>(
      "GET",
      `/api/file?path=${encodeURIComponent(path)}`,
    ),
  symbols: (path: string) =>
    request<{ path: string; symbols: SymbolInfo[] | null }>("GET", `/api/symbols?path=${encodeURIComponent(path)}`),
  open: (path: string, line?: number) => request<void>("POST", "/api/open", { path, line }),
  canvasProposal: (body: { title: string; note?: string; operations: Operation[]; elements: unknown[] }) =>
    request<{ id: string }>("POST", "/api/changesets/canvas", body),
  review: (id: string, decision: "approve" | "reject", note?: string) =>
    request<Snapshot>("POST", `/api/changesets/${encodeURIComponent(id)}/review`, { decision, note }),
  commitPlan: (id: string) => request<CommitPlan>("GET", `/api/changesets/${encodeURIComponent(id)}/commit`),
  commit: (id: string, message: string, files: string[]) =>
    request<{ sha: string }>("POST", `/api/changesets/${encodeURIComponent(id)}/commit`, { message, files }),
  ideas: {
    create: (title: string) => request<{ id: string }>("POST", "/api/ideas", { title }),
    update: (id: string, body: { title?: string; note?: string }) => request<void>("PUT", ideaUrl(id), body),
    remove: (id: string) => request<void>("DELETE", ideaUrl(id)),
    setArchitecture: (id: string, body: { architecture: Architecture } | { yaml: string }) =>
      request<void>("PUT", ideaUrl(id, "architecture"), body),
    apply: (id: string, operations: Operation[]) => request<void>("POST", ideaUrl(id, "operations"), { operations }),
    saveLayout: (id: string, layout: Layout) => request<void>("PUT", ideaUrl(id, "layout"), layout),
    saveSketches: (id: string, sketches: unknown) => request<void>("PUT", ideaUrl(id, "sketches"), sketches),
    action: (id: string, action: IdeaAction, extra?: { index?: number; take_theirs?: boolean }) =>
      request<{ id?: string; changeset?: string; conflicts?: number }>("POST", ideaUrl(id, "action"), {
        action,
        ...extra,
      }),
  },
};

export type IdeaAction =
  | "fork"
  | "drop_fork"
  | "update_from_main"
  | "resolve"
  | "duplicate"
  | "promote"
  | "back_to_draft";

function ideaUrl(id: string, sub?: string) {
  return `/api/ideas/${encodeURIComponent(id)}${sub ? `/${sub}` : ""}`;
}

/** WebSocket with automatic reconnection. */
export function connect(
  onMessage: (msg: ServerMessage) => void,
  onStatus: (connected: boolean) => void,
): () => void {
  let ws: WebSocket | null = null;
  let closed = false;
  let retry: ReturnType<typeof setTimeout> | undefined;

  const open = () => {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    ws = new WebSocket(`${proto}://${location.host}/api/ws`);
    ws.onopen = () => onStatus(true);
    ws.onmessage = (ev) => {
      try {
        onMessage(JSON.parse(ev.data));
      } catch (e) {
        console.error("pviz: invalid message", e);
      }
    };
    ws.onclose = () => {
      onStatus(false);
      if (!closed) retry = setTimeout(open, 1500);
    };
  };
  open();

  return () => {
    closed = true;
    clearTimeout(retry);
    ws?.close();
  };
}

export const fileRefPath = (f: FileRef) => (typeof f === "string" ? f : f.path);
