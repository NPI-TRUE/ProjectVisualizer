// Right sidebar in fork mode: edits a component of an idea's fork. Every change is sent as
// operations, applied by the server to the fork file (never to .viz/architecture.yaml).

import { useEffect, useState } from "react";

import { api, type Component, type Edge, type FileRef, type Idea, type Operation } from "./api";
import { MARK_STYLE } from "./diagram";

interface Props {
  idea: Idea;
  /** From the fork's view: may be a component removed in the idea (shown faded). */
  component: Component;
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onCollapseGroup: (groupId: string) => void;
  notify: (msg: string) => void;
  /** The canvas is in view mode: the panel only shows the component. */
  viewOnly?: boolean;
}

const NEW_GROUP = "\u0000new";

const filesToText = (files: FileRef[] | undefined) =>
  (files ?? []).map((f) => (typeof f === "string" ? f : f.symbol ? `${f.path}::${f.symbol}` : f.path)).join("\n");

function textToFiles(text: string): FileRef[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .map((l) => {
      const i = l.indexOf("::");
      return i > 0 ? { path: l.slice(0, i).trim(), symbol: l.slice(i + 2).trim() } : l;
    });
}

export function slugId(text: string) {
  const s = text
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "")
    .slice(0, 40);
  if (!s) return "group";
  return /^[0-9]/.test(s) ? `g_${s}` : s;
}

export function ForkComponentPanel({ idea, component, onClose, onSelectComponent, onCollapseGroup, notify, viewOnly = false }: Props) {
  const fork = idea.fork!;
  const view = fork.view;
  const arch = fork.architecture;
  const locked = idea.state === "implementing" || idea.state === "integrated";
  const mark = view.components[component.id];
  const removed = mark?.state === "removed";
  const readOnly = locked || removed || viewOnly;

  const [label, setLabel] = useState(component.label ?? "");
  const [kind, setKind] = useState(component.kind ?? "");
  const [description, setDescription] = useState(component.description ?? "");
  const [files, setFiles] = useState(filesToText(component.files));
  const [newEdge, setNewEdge] = useState<{ dir: "out" | "in"; other: string; label: string }>({
    dir: "out",
    other: "",
    label: "",
  });

  // Follow changes coming from the server (YAML tab, another panel...).
  useEffect(() => setLabel(component.label ?? ""), [component.label]);
  useEffect(() => setKind(component.kind ?? ""), [component.kind]);
  useEffect(() => setDescription(component.description ?? ""), [component.description]);
  const filesText = filesToText(component.files);
  useEffect(() => setFiles(filesText), [filesText]);

  const apply = async (ops: Operation[]) => {
    try {
      await api.ideas.apply(idea.id, ops);
    } catch (e) {
      notify(`Could not change the idea: ${(e as Error).message}`);
    }
  };
  const set = (patch: Partial<Omit<Component, "id">>) => apply([{ op: "modify_component", id: component.id, set: patch }]);

  const saveText = (field: "label" | "kind" | "description", value: string) => {
    const v = value.trim();
    if (v !== (component[field] ?? "")) void set({ [field]: v });
  };

  const changeGroup = async (value: string) => {
    if (value === NEW_GROUP) {
      const name = prompt("Name of the new group")?.trim();
      if (!name) return;
      let id = slugId(name);
      for (let n = 2; arch.groups.some((g) => g.id === id); n++) id = `${slugId(name)}_${n}`;
      await apply([
        { op: "add_group", group: { id, label: name } },
        { op: "modify_component", id: component.id, set: { group: id } },
      ]);
      return;
    }
    if (value !== (component.group ?? "")) await set({ group: value });
  };

  const group = arch.groups.find((g) => g.id === component.group);
  const renameGroup = () => {
    if (!group) return;
    const name = prompt("New name of the group", group.label ?? group.id)?.trim();
    if (name && name !== group.label) void apply([{ op: "modify_group", id: group.id, set: { label: name } }]);
  };
  const removeGroup = () => {
    if (!group) return;
    const members = arch.components.filter((c) => c.group === group.id).length;
    if (confirm(`Remove the group “${group.label ?? group.id}”? Its ${members} component(s) stay, ungrouped.`)) {
      void apply([{ op: "remove_group", id: group.id }]);
    }
  };

  const removeComponent = () => {
    if (confirm(`Remove “${component.label ?? component.id}” (and its edges) from this idea?`)) {
      void apply([{ op: "remove_component", id: component.id }]);
      onClose();
    }
  };

  /** Brings back a component removed in the idea, with its edges. */
  const restore = () => {
    const { origin: _origin, ...c } = component;
    const present = new Set(arch.components.map((x) => x.id));
    present.add(c.id);
    const edges = view.architecture.edges.filter(
      (e) => (e.from === c.id || e.to === c.id) && present.has(e.from) && present.has(e.to),
    );
    if (c.group && !arch.groups.some((g) => g.id === c.group)) delete c.group;
    void apply([{ op: "add_component", component: c }, ...edges.map((edge) => ({ op: "add_edge" as const, edge }))]);
  };

  const label_ = (id: string) => view.architecture.components.find((c) => c.id === id)?.label ?? id;
  const edges = view.architecture.edges.filter((e) => e.from === component.id || e.to === component.id);
  const edgeMark = (e: Edge) => view.edges[`${e.from}->${e.to}`];
  const others = arch.components.filter((c) => c.id !== component.id);
  const kinds = [...new Set(arch.components.map((c) => c.kind).filter(Boolean))] as string[];

  const addEdge = () => {
    if (!newEdge.other) return;
    const edge: Edge =
      newEdge.dir === "out" ? { from: component.id, to: newEdge.other } : { from: newEdge.other, to: component.id };
    if (newEdge.label.trim()) edge.label = newEdge.label.trim();
    void apply([{ op: "add_edge", edge }]);
    setNewEdge({ ...newEdge, other: "", label: "" });
  };

  return (
    <aside className="pviz-panel pviz-fork-panel">
      <header>
        <div>
          <div className="pviz-fork-kicker">{idea.title}</div>
          <h2>{component.label ?? component.id}</h2>
          <div className="pviz-meta">
            <code>{component.id}</code>
            {readOnly && component.kind && <span className="pviz-tag">{component.kind}</span>}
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
        <div className="pviz-mark-banner" style={{ borderColor: MARK_STYLE[mark.state].color, cursor: "default" }}>
          <b style={{ color: MARK_STYLE[mark.state].color }}>
            {MARK_STYLE[mark.state].symbol}{" "}
            {mark.state === "added" ? "new in this idea" : mark.state === "removed" ? "removed in this idea" : "modified in this idea"}
          </b>
          {mark.fields && mark.fields.length > 0 && <div className="pviz-mark-title">Changed: {mark.fields.join(", ")}</div>}
          {removed && !locked && !viewOnly && (
            <div className="pviz-row">
              <button className="pviz-small-button" onClick={restore}>
                Restore
              </button>
            </div>
          )}
        </div>
      )}
      {locked && <p className="pviz-hint">The idea is {idea.state}: its fork is read-only.</p>}
      {!locked && viewOnly && <p className="pviz-hint">View mode: switch to Edit (top of the canvas) to change the idea.</p>}

      {readOnly ? (
        <>
          {component.description && <p className="pviz-description">{component.description}</p>}
          <section>
            <h3>Files</h3>
            {(component.files ?? []).length === 0 && <p className="pviz-empty">No linked files.</p>}
            <ul className="pviz-files">
              {(component.files ?? []).map((f, i) => {
                const path = typeof f === "string" ? f : f.path;
                const symbol = typeof f === "string" ? undefined : f.symbol;
                return (
                  <li key={i} className="pviz-glob">
                    {path}
                    {symbol && <span className="pviz-symbol">::{symbol}</span>}
                  </li>
                );
              })}
            </ul>
          </section>
        </>
      ) : (
        <div className="pviz-form">
          <label>
            Label
            <input
              value={label}
              disabled={readOnly}
              onChange={(e) => setLabel(e.target.value)}
              onBlur={() => saveText("label", label)}
              onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
            />
          </label>
          <label>
            Kind
            <input
              value={kind}
              list="pviz-kinds"
              disabled={readOnly}
              placeholder="module, dataset, model, service…"
              onChange={(e) => setKind(e.target.value)}
              onBlur={() => saveText("kind", kind)}
              onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
            />
            <datalist id="pviz-kinds">
              {kinds.map((k) => (
                <option key={k} value={k} />
              ))}
            </datalist>
          </label>
          <label>
            Group
            <div className="pviz-row">
              <select value={component.group ?? ""} disabled={readOnly} onChange={(e) => void changeGroup(e.target.value)}>
                <option value="">(none)</option>
                {arch.groups.map((g) => (
                  <option key={g.id} value={g.id}>
                    {g.label ?? g.id}
                  </option>
                ))}
                <option value={NEW_GROUP}>New group…</option>
              </select>
              {group && !readOnly && (
                <>
                  <button className="pviz-small-button" onClick={renameGroup} title="Rename the group">
                    Rename
                  </button>
                  <button className="pviz-small-button" onClick={removeGroup} title="Remove the group">
                    Remove
                  </button>
                </>
              )}
            </div>
          </label>
          <label>
            Description
            <textarea
              rows={3}
              value={description}
              disabled={readOnly}
              onChange={(e) => setDescription(e.target.value)}
              onBlur={() => saveText("description", description)}
            />
          </label>
          <label>
            Files <span className="pviz-hint">one per line: path, glob, or path::symbol</span>
            <textarea
              rows={3}
              className="pviz-yaml"
              value={files}
              disabled={readOnly}
              placeholder="Optional: the agent fills them in when implementing"
              onChange={(e) => setFiles(e.target.value)}
              onBlur={() => {
                if (files.trim() !== filesText.trim()) void set({ files: textToFiles(files) });
              }}
            />
          </label>
        </div>
      )}

      <section>
        <h3>Edges</h3>
        {edges.length === 0 && <p className="pviz-empty">No edges.</p>}
        <ul className="pviz-links">
          {edges.map((e, i) => {
            const m = edgeMark(e);
            const out = e.from === component.id;
            const other = out ? e.to : e.from;
            return (
              <li key={i} style={m ? { color: MARK_STYLE[m.state].color } : undefined}>
                {out ? "→" : "←"} <button onClick={() => onSelectComponent(other)}>{label_(other)}</button>
                {e.label && <span className="pviz-edge-label">{e.label}</span>}
                {m && <span className="pviz-edge-label">{MARK_STYLE[m.state].symbol}</span>}
                {!readOnly && m?.state !== "removed" && (
                  <button
                    className="pviz-icon-button pviz-remove"
                    title="Remove this edge (all edges between the two components)"
                    onClick={() => void apply([{ op: "remove_edge", edge: { from: e.from, to: e.to } }])}
                  >
                    ×
                  </button>
                )}
              </li>
            );
          })}
        </ul>
        {!readOnly && others.length > 0 && (
          <div className="pviz-add-edge">
            <select
              value={newEdge.dir}
              onChange={(e) => setNewEdge({ ...newEdge, dir: e.target.value as "out" | "in" })}
              title="Direction"
            >
              <option value="out">→ to</option>
              <option value="in">← from</option>
            </select>
            <select value={newEdge.other} onChange={(e) => setNewEdge({ ...newEdge, other: e.target.value })}>
              <option value="">component…</option>
              {others.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.label ?? c.id}
                </option>
              ))}
            </select>
            <input
              value={newEdge.label}
              placeholder="label"
              onChange={(e) => setNewEdge({ ...newEdge, label: e.target.value })}
              onKeyDown={(e) => e.key === "Enter" && addEdge()}
            />
            <button className="pviz-small-button" disabled={!newEdge.other} onClick={addEdge}>
              Add
            </button>
          </div>
        )}
      </section>

      {!readOnly && (
        <section>
          <button className="pviz-small-button danger" onClick={removeComponent}>
            Remove component
          </button>
        </section>
      )}
    </aside>
  );
}
