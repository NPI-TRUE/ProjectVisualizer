import type { Activity, Component, Group, ResolvedFile, Snapshot } from "./api";
import { MARK_STYLE, STATUS_LABEL } from "./diagram";
import type { PreviewTarget } from "./FilePreview";

interface Props {
  component: Component;
  project: Snapshot;
  /** Recent changes to the files of this component, newest first. */
  activity: Activity[];
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onPreview: (target: PreviewTarget) => void;
  onOpen: (path: string, line?: number) => void;
  onShowProposals: () => void;
  onCollapseGroup: (groupId: string) => void;
}

const MAX_ACTIVITY = 10;
const ACTIVITY_SIGN = { created: "+", modified: "~", deleted: "−" } as const;

/** Right sidebar with the details of the selected component. */
export function ComponentPanel({
  component,
  project,
  activity,
  onClose,
  onSelectComponent,
  onPreview,
  onOpen,
  onShowProposals,
  onCollapseGroup,
}: Props) {
  const arch = project.view.architecture;
  const mark = project.view.components[component.id];
  const markCs = mark && project.changesets.find((c) => c.id === mark.changeset);
  const label = (id: string) => arch.components.find((c) => c.id === id)?.label ?? id;
  const incoming = arch.edges.filter((e) => e.to === component.id);
  const outgoing = arch.edges.filter((e) => e.from === component.id);
  const group = arch.groups.find((g) => g.id === component.group);
  const files = project.files[component.id] ?? [];

  return (
    <aside className="pviz-panel">
      <header>
        <div>
          <h2>{component.label ?? component.id}</h2>
          <div className="pviz-meta">
            <code>{component.id}</code>
            {component.kind && <span className="pviz-tag">{component.kind}</span>}
            {group && (
              <button
                className="pviz-tag muted pviz-tag-button"
                onClick={() => onCollapseGroup(group.id)}
                title="Collapse this group into a single box"
              >
                {group.label ?? group.id} ▴
              </button>
            )}
          </div>
        </div>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
          ×
        </button>
      </header>

      {mark && (
        <button
          className="pviz-mark-banner"
          style={{ borderColor: MARK_STYLE[mark.state].color }}
          onClick={onShowProposals}
        >
          <b style={{ color: MARK_STYLE[mark.state].color }}>
            {MARK_STYLE[mark.state].symbol} {MARK_STYLE[mark.state].label}
          </b>{" "}
          in proposal <code>{mark.changeset}</code> ({STATUS_LABEL[mark.status]})
          {markCs && <div className="pviz-mark-title">{markCs.title}</div>}
          {mark.fields && mark.fields.length > 0 && (
            <div className="pviz-mark-title">Changed fields: {mark.fields.join(", ")}</div>
          )}
        </button>
      )}

      {component.description && <p className="pviz-description">{component.description}</p>}

      <section>
        <h3>Files</h3>
        {files.length === 0 && <p className="pviz-empty">No linked files.</p>}
        <ul className="pviz-files">
          {files.map((f) => (
            <li key={f.pattern + (f.symbol ?? "")}>
              {f.matches.length === 0 ? (
                <div className="pviz-file broken" title="No matching file">
                  ⚠ {f.pattern}
                  {f.symbol && <span className="pviz-symbol">::{f.symbol}</span>}
                </div>
              ) : f.matches.length === 1 && f.matches[0] === f.pattern ? (
                <FileRow path={f.pattern} file={f} onPreview={onPreview} onOpen={onOpen} />
              ) : (
                <>
                  <div className="pviz-glob">
                    {f.pattern} <span className="pviz-count">{f.matches.length}</span>
                  </div>
                  <ul>
                    {f.matches.map((m) => (
                      <li key={m}>
                        <FileRow path={m} file={f} onPreview={onPreview} onOpen={onOpen} />
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </li>
          ))}
        </ul>
      </section>

      {activity.length > 0 && (
        <section>
          <h3>Recent activity</h3>
          <ul className="pviz-activity">
            {activity.slice(0, MAX_ACTIVITY).map((a, i) => (
              <li key={i} title={`${a.kind} at ${new Date(a.at).toLocaleString()}`}>
                <span className={`pviz-activity-kind ${a.kind}`}>{ACTIVITY_SIGN[a.kind]}</span>
                {a.kind === "deleted" ? (
                  <span className="pviz-link">{a.path}</span>
                ) : (
                  <button className="pviz-link" onClick={() => onPreview({ path: a.path })}>
                    {a.path}
                  </button>
                )}
                <time>{formatTime(a.at)}</time>
              </li>
            ))}
          </ul>
        </section>
      )}

      {(incoming.length > 0 || outgoing.length > 0) && (
        <section>
          <h3>Edges</h3>
          <ul className="pviz-links">
            {incoming.map((e, i) => (
              <li key={`in${i}`}>
                ← <button onClick={() => onSelectComponent(e.from)}>{label(e.from)}</button>
                {e.label && <span className="pviz-edge-label">{e.label}</span>}
              </li>
            ))}
            {outgoing.map((e, i) => (
              <li key={`out${i}`}>
                → <button onClick={() => onSelectComponent(e.to)}>{label(e.to)}</button>
                {e.label && <span className="pviz-edge-label">{e.label}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}

      {(component.runs || (component.metrics?.length ?? 0) > 0) && (
        <section>
          <h3>Experiments</h3>
          {component.runs && (
            <p>
              Run: <code>{component.runs}</code>
            </p>
          )}
          {component.metrics && component.metrics.length > 0 && (
            <p>
              Metrics: {component.metrics.map((m) => <code key={m}>{m}</code>)}
            </p>
          )}
          <p className="pviz-empty">Run charts will come with the W&amp;B integration.</p>
        </section>
      )}

      {component.origin && (
        <p className="pviz-origin">
          Introduced by <code>{component.origin}</code>
        </p>
      )}
    </aside>
  );
}

function FileRow({
  path,
  file,
  onPreview,
  onOpen,
}: {
  path: string;
  file: ResolvedFile;
  onPreview: (t: PreviewTarget) => void;
  onOpen: (p: string, line?: number) => void;
}) {
  const symbol = file.symbol;
  const loc = file.location?.path === path ? file.location : null;
  const missing = symbol && !file.location;
  return (
    <div className="pviz-file">
      <button
        className={`pviz-file-name ${missing ? "broken" : ""}`}
        onClick={() => onPreview({ path, line: loc?.line, endLine: loc?.end_line })}
        title={missing ? `Symbol '${symbol}' not found` : "Preview"}
      >
        {path}
        {symbol && <span className="pviz-symbol">::{symbol}</span>}
        {loc && <span className="pviz-line-ref">:{loc.line}</span>}
        {missing && " ⚠"}
      </button>
      <button className="pviz-small-button" onClick={() => onOpen(path, loc?.line)} title="Open in editor">
        Open
      </button>
    </div>
  );
}

function formatTime(iso: string) {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  const sameDay = d.toDateString() === new Date().toDateString();
  return d.toLocaleString("en-GB", sameDay
    ? { hour: "2-digit", minute: "2-digit", second: "2-digit" }
    : { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

interface GroupPanelProps {
  group: Group;
  project: Snapshot;
  /** All recent activity (filtered here by member). */
  activity: Activity[];
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onExpand: () => void;
}

/** Right sidebar of a collapsed group: its members, open proposals and recent activity. */
export function GroupPanel({ group, project, activity, onClose, onSelectComponent, onExpand }: GroupPanelProps) {
  const arch = project.view.architecture;
  const members = arch.components.filter((c) => c.group === group.id);
  const ids = new Set(members.map((c) => c.id));
  const recent = activity.filter((a) => a.components.some((c) => ids.has(c)));

  return (
    <aside className="pviz-panel">
      <header>
        <div>
          <h2>{group.label ?? group.id}</h2>
          <div className="pviz-meta">
            <code>{group.id}</code>
            <span className="pviz-tag muted">collapsed group</span>
          </div>
        </div>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
          ×
        </button>
      </header>

      <button className="pviz-button primary pviz-expand" onClick={onExpand}>
        ▾ Expand group
      </button>

      <section>
        <h3>Components ({members.length})</h3>
        <ul className="pviz-links">
          {members.map((c) => {
            const mark = project.view.components[c.id];
            return (
              <li key={c.id}>
                <button onClick={() => onSelectComponent(c.id)} title={c.description}>
                  {c.label ?? c.id}
                </button>
                {c.kind && <span className="pviz-edge-label">{c.kind}</span>}
                {mark && (
                  <span className="pviz-edge-label" style={{ color: MARK_STYLE[mark.state].color }}>
                    {MARK_STYLE[mark.state].symbol} {mark.changeset}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      </section>

      {recent.length > 0 && (
        <section>
          <h3>Recent activity</h3>
          <ul className="pviz-activity">
            {recent.slice(0, MAX_ACTIVITY).map((a, i) => (
              <li key={i} title={`${a.kind} at ${new Date(a.at).toLocaleString()}`}>
                <span className={`pviz-activity-kind ${a.kind}`}>{ACTIVITY_SIGN[a.kind]}</span>
                <span className="pviz-link">{a.path}</span>
                <time>{formatTime(a.at)}</time>
              </li>
            ))}
          </ul>
        </section>
      )}
    </aside>
  );
}
