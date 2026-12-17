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
  | { op: "remove_group"; id: string };

export interface Changeset {
  id: string;
  title: string;
  note?: string;
  origin: "chat" | "canvas";
  author?: string;
  status: ChangesetStatus;
  created?: string;
  updated?: string;
  review?: { decision: "approve" | "reject"; note?: string; at?: string };
  operations: Operation[];
  /** Canvas proposals: the elements drawn by the user. */
  sketch?: unknown[];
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
  view: Overlay;
}

export type ChangedPart = "all" | "config" | "architecture" | "layout" | "sketches" | "changesets" | "files";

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

export const api = {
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
};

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
