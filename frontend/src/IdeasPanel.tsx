// Left sidebar with the user's ideas (DESIGN.md §7): notes about possible changes of the
// architecture, each with an optional fork edited by hand.

import { useEffect, useMemo, useRef, useState } from "react";

import { api, type Conflict, type Idea, type IdeaState, type Snapshot } from "./api";
import { STATUS_LABEL } from "./diagram";
import { renderMarkdown } from "./markdown";
import { OperationRow } from "./ProposalsPanel";

const NOTE_SAVE_DELAY_MS = 700;

export const IDEA_STATE_LABEL: Record<IdeaState, string> = {
  draft: "draft",
  implementing: "implementing",
  integrated: "integrated",
  abandoned: "abandoned",
};

interface Props {
  project: Snapshot;
  openId: string | null;
  onOpenIdea: (id: string | null) => void;
  /** Idea whose fork is shown on the canvas. */
  forkId: string | null;
  onShowFork: (id: string | null) => void;
  collapsed: boolean;
  onCollapse: (collapsed: boolean) => void;
  onClose: () => void;
  /** Selects a component of the idea's fork on the canvas (opening the fork if needed). */
  onSelectComponent: (ideaId: string, componentId: string) => void;
  onShowProposals: () => void;
  notify: (msg: string) => void;
}

export function IdeasPanel(props: Props) {
  const { project, openId, collapsed, onCollapse, onOpenIdea } = props;
  const idea = project.ideas.find((i) => i.id === openId) ?? null;

  if (collapsed) {
    return (
      <aside className="pviz-ideas-strip" onClick={() => onCollapse(false)} title="Show the ideas panel">
        <span>💡</span>
        <span className="pviz-ideas-strip-title">{idea ? idea.title : "Ideas"}</span>
      </aside>
    );
  }

  return (
    <aside className="pviz-panel pviz-ideas-panel">
      {idea ? (
        <IdeaDetail key={idea.id} idea={idea} {...props} />
      ) : (
        <IdeaList {...props} onOpen={(id) => onOpenIdea(id)} />
      )}
    </aside>
  );
}

function PanelHeader({ title, onCollapse, onClose }: { title: string; onCollapse: () => void; onClose: () => void }) {
  return (
    <header>
      <h2>{title}</h2>
      <div className="pviz-header-buttons">
        <button className="pviz-icon-button" onClick={onCollapse} aria-label="Collapse" title="Collapse the panel">
          «
        </button>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
          ×
        </button>
      </div>
    </header>
  );
}

// ---------------------------------------------------------------------------
// list
// ---------------------------------------------------------------------------

function IdeaList({ project, onOpen, onCollapse, onClose, notify }: Props & { onOpen: (id: string) => void }) {
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);

  const create = async () => {
    const t = title.trim();
    if (!t) return;
    setBusy(true);
    try {
      const { id } = await api.ideas.create(t);
      setTitle("");
      onOpen(id);
    } catch (e) {
      notify(`Could not create the idea: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };

  const ideas = project.ideas;
  const drafts = ideas.filter((i) => i.state === "draft");
  const implementing = ideas.filter((i) => i.state === "implementing");
  const history = ideas.filter((i) => i.state === "integrated" || i.state === "abandoned");

  return (
    <>
      <PanelHeader title="Ideas" onCollapse={() => onCollapse(true)} onClose={onClose} />
      <p className="pviz-approval">
        Notes on how the architecture could change. Fork it to experiment by hand: the real one is not touched.
      </p>

      <div className="pviz-new-idea">
        <input
          value={title}
          placeholder="New idea…"
          onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && !busy && create()}
        />
        <button className="pviz-button primary" disabled={busy || !title.trim()} onClick={create}>
          Add
        </button>
      </div>

      {ideas.length === 0 && <p className="pviz-empty">No ideas yet.</p>}

      {drafts.length > 0 && (
        <section>
          <h3>Drafts</h3>
          <IdeaTree ideas={drafts} onOpen={onOpen} />
        </section>
      )}
      {implementing.length > 0 && (
        <section>
          <h3>Implementing</h3>
          <IdeaTree ideas={implementing} onOpen={onOpen} />
        </section>
      )}
      {history.length > 0 && (
        <section>
          <details>
            <summary>
              <h3>History ({history.length})</h3>
            </summary>
            <IdeaTree ideas={history} onOpen={onOpen} />
          </details>
        </section>
      )}
    </>
  );
}

/** Ideas with the ones derived from them ("Duplicate") nested below. */
function IdeaTree({ ideas, onOpen }: { ideas: Idea[]; onOpen: (id: string) => void }) {
  const ids = new Set(ideas.map((i) => i.id));
  const children = (parent: string) => ideas.filter((i) => i.derived_from === parent);
  const roots = ideas.filter((i) => !i.derived_from || !ids.has(i.derived_from));
  const render = (i: Idea, depth: number, seen: Set<string>): JSX.Element[] => {
    if (seen.has(i.id)) return [];
    seen.add(i.id);
    return [
      <IdeaRow key={i.id} idea={i} depth={depth} onOpen={onOpen} />,
      ...children(i.id).flatMap((c) => render(c, depth + 1, seen)),
    ];
  };
  const seen = new Set<string>();
  return <ul className="pviz-idea-list">{roots.flatMap((r) => render(r, 0, seen))}</ul>;
}

function IdeaRow({ idea, depth, onOpen }: { idea: Idea; depth: number; onOpen: (id: string) => void }) {
  const changes = idea.fork?.changes.length ?? 0;
  return (
    <li style={{ paddingLeft: depth * 14 }}>
      <button className={`pviz-idea-row state-${idea.state}`} onClick={() => onOpen(idea.id)}>
        <span className="pviz-idea-row-title">
          {depth > 0 && <span className="pviz-muted">↳ </span>}
          {idea.title}
        </span>
        <span className="pviz-cs-meta">
          {formatDate(idea.updated ?? idea.created)}
          {idea.author && ` · by ${idea.author}`}
          {idea.fork && ` · fork, ${changes} ${changes === 1 ? "change" : "changes"}`}
          {idea.fork && idea.fork.behind > 0 && " · behind main"}
          {idea.branch && ` · ${idea.branch}`}
        </span>
      </button>
      {idea.state !== "draft" && <span className={`pviz-status idea-${idea.state}`}>{IDEA_STATE_LABEL[idea.state]}</span>}
    </li>
  );
}

// ---------------------------------------------------------------------------
// detail
// ---------------------------------------------------------------------------

function IdeaDetail({
  idea,
  project,
  forkId,
  onShowFork,
  onOpenIdea,
  onCollapse,
  onClose,
  onSelectComponent,
  onShowProposals,
  notify,
}: Props & { idea: Idea }) {
  const [tab, setTab] = useState<"note" | "yaml">("note");
  const [busy, setBusy] = useState(false);
  const fork = idea.fork;
  const locked = idea.state === "implementing" || idea.state === "integrated";
  const onCanvas = forkId === idea.id;

  const run = async (what: string, fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      notify(`${what}: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };

  const action = (name: Parameters<typeof api.ideas.action>[1], what: string, extra?: { index?: number; take_theirs?: boolean }) =>
    run(what, () => api.ideas.action(idea.id, name, extra));

  const prompt = `Implement the pviz idea ${idea.id} (${idea.title}).`;
  const copyPrompt = async () => {
    try {
      await navigator.clipboard.writeText(prompt);
      notify("Copied: paste it to your agent.");
    } catch {
      notify(`Tell your agent: “${prompt}”`);
    }
  };

  return (
    <>
      <div className="pviz-idea-nav">
        <button className="pviz-link" onClick={() => onOpenIdea(null)}>
          ← All ideas
        </button>
        <div className="pviz-header-buttons">
          <button className="pviz-icon-button" onClick={() => onCollapse(true)} aria-label="Collapse" title="Collapse the panel">
            «
          </button>
          <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
            ×
          </button>
        </div>
      </div>

      <TitleInput idea={idea} notify={notify} />
      <div className="pviz-meta">
        <code>{idea.id}</code>
        <span className={`pviz-status idea-${idea.state}`}>{IDEA_STATE_LABEL[idea.state]}</span>
        {idea.derived_from && <span className="pviz-tag muted">from {idea.derived_from}</span>}
        {idea.author && (
          <span className="pviz-tag muted" title="Written by the agent with create_idea">
            by {idea.author}
          </span>
        )}
      </div>
      <StateLine idea={idea} branch={project.branch} onShowProposals={onShowProposals} />

      {fork && (
        <div className="pviz-tabs">
          <button className={tab === "note" ? "active" : ""} onClick={() => setTab("note")}>
            Note
          </button>
          <button className={tab === "yaml" ? "active" : ""} onClick={() => setTab("yaml")}>
            Fork YAML
          </button>
        </div>
      )}

      {tab === "yaml" && fork ? (
        <YamlEditor idea={idea} locked={locked} notify={notify} />
      ) : (
        <NoteEditor idea={idea} notify={notify} />
      )}

      <section>
        <h3>Fork of the architecture</h3>
        {!fork ? (
          <>
            <p className="pviz-hint">
              Copy the current architecture into this idea and change it by hand: boxes, edges and groups. The real
              architecture is not touched.
            </p>
            <button className="pviz-button primary" disabled={busy} onClick={() => action("fork", "Could not fork")}>
              Fork current architecture
            </button>
          </>
        ) : (
          <>
            <div className="pviz-row">
              <button
                className={`pviz-button ${onCanvas ? "" : "primary"}`}
                onClick={() => onShowFork(onCanvas ? null : idea.id)}
              >
                {onCanvas ? "Back to main" : "Open on canvas"}
              </button>
              {locked && <span className="pviz-hint">Read-only while {IDEA_STATE_LABEL[idea.state]}.</span>}
            </div>

            {fork.behind > 0 && !locked && (
              <div className="pviz-behind">
                Main changed since the fork ({fork.behind} {fork.behind === 1 ? "change" : "changes"})
                {fork.merge_conflicts > 0 && `, ${fork.merge_conflicts} on elements you changed too`}.
                <button
                  className="pviz-small-button"
                  disabled={busy}
                  onClick={() =>
                    run("Could not update", async () => {
                      const r = await api.ideas.action(idea.id, "update_from_main");
                      notify(
                        r.conflicts
                          ? `Updated from main: ${r.conflicts} conflict(s) to review.`
                          : "Updated from main.",
                      );
                    })
                  }
                >
                  Update from main
                </button>
              </div>
            )}

            {fork.conflicts.length > 0 && (
              <div className="pviz-conflicts">
                <b>Conflicts with main</b>
                <p className="pviz-hint">Changed both here and in main: your version is kept until you choose.</p>
                <ul>
                  {fork.conflicts.map((c, i) => (
                    <ConflictRow
                      key={`${c.kind}:${c.id}:${c.field ?? ""}`}
                      conflict={c}
                      disabled={busy || locked}
                      onKeep={() => action("resolve", "Could not resolve", { index: i, take_theirs: false })}
                      onTake={() => action("resolve", "Could not resolve", { index: i, take_theirs: true })}
                    />
                  ))}
                </ul>
              </div>
            )}

            <h3>Changes ({fork.changes.length})</h3>
            {fork.changes.length === 0 ? (
              <p className="pviz-empty">
                No changes yet. Open it on the canvas: click a box to edit it, or draw new boxes and arrows.
              </p>
            ) : (
              <ul className="pviz-ops">
                {fork.changes.map((op, i) => (
                  <li key={i}>
                    <OperationRow op={op} onSelectComponent={(cid) => onSelectComponent(idea.id, cid)} />
                  </li>
                ))}
              </ul>
            )}
          </>
        )}
      </section>

      <section>
        <h3>Implement</h3>
        {idea.state === "draft" || idea.state === "abandoned" ? (
          <>
            <p className="pviz-hint">
              Ask your agent to implement it: it creates the branch <code>idea/…</code> and a proposal from the
              {fork ? " fork" : " note"}.
            </p>
            <div className="pviz-row">
              <button className="pviz-button primary" onClick={copyPrompt} title={prompt}>
                Copy agent prompt
              </button>
              {fork && fork.changes.length > 0 && (
                <button
                  className="pviz-button"
                  disabled={busy || fork.conflicts.length > 0}
                  title="Create a draft proposal on the current branch, without a branch and without the agent"
                  onClick={() =>
                    run("Could not create the proposal", async () => {
                      const r = await api.ideas.action(idea.id, "promote");
                      notify(`${r.changeset} created as a draft.`);
                      onShowProposals();
                    })
                  }
                >
                  Promote to proposal
                </button>
              )}
            </div>
          </>
        ) : (
          <p className="pviz-hint">
            {idea.state === "implementing" ? "Being implemented." : "Implemented and merged."}
          </p>
        )}
      </section>

      <section className="pviz-idea-actions">
        <button
          className="pviz-small-button"
          disabled={busy}
          onClick={() =>
            run("Could not duplicate", async () => {
              const r = await api.ideas.action(idea.id, "duplicate");
              if (r.id) onOpenIdea(r.id);
            })
          }
        >
          Duplicate
        </button>
        {idea.state === "abandoned" && (
          <button className="pviz-small-button" disabled={busy} onClick={() => action("back_to_draft", "Error")}>
            Back to draft
          </button>
        )}
        {fork && !locked && (
          <button
            className="pviz-small-button"
            disabled={busy}
            onClick={() => {
              if (confirm("Remove the fork of this idea? The note stays.")) {
                if (onCanvas) onShowFork(null);
                void action("drop_fork", "Could not remove the fork");
              }
            }}
          >
            Remove fork
          </button>
        )}
        <button
          className="pviz-small-button danger"
          disabled={busy}
          onClick={() => {
            const extra = idea.state === "implementing" ? " Its branch and proposal are not touched." : "";
            if (confirm(`Delete the idea “${idea.title}”?${extra}`)) {
              if (onCanvas) onShowFork(null);
              onOpenIdea(null);
              void run("Could not delete", () => api.ideas.remove(idea.id));
            }
          }}
        >
          Delete
        </button>
      </section>
    </>
  );
}

function StateLine({ idea, branch, onShowProposals }: { idea: Idea; branch: string | null; onShowProposals: () => void }) {
  if (idea.state === "draft") return null;
  const cs = idea.changeset && (
    <button className="pviz-link" onClick={onShowProposals}>
      {idea.changeset}
    </button>
  );
  return (
    <p className="pviz-hint">
      {idea.branch ? (
        <>
          Branch <code>{idea.branch}</code>
          {idea.base_branch && <> from <code>{idea.base_branch}</code></>}
          {branch === idea.branch && " (current)"}
        </>
      ) : (
        "Proposal on the current branch"
      )}
      {cs && <> · {cs}</>}
      {idea.changeset_status && ` (${STATUS_LABEL[idea.changeset_status]})`}
      {idea.state === "abandoned" && " · the branch or the proposal is gone"}
    </p>
  );
}

function TitleInput({ idea, notify }: { idea: Idea; notify: (m: string) => void }) {
  const [title, setTitle] = useState(idea.title);
  useEffect(() => setTitle(idea.title), [idea.title]);
  const save = () => {
    const t = title.trim();
    if (!t) {
      setTitle(idea.title);
      return;
    }
    if (t !== idea.title) api.ideas.update(idea.id, { title: t }).catch((e) => notify(`Could not rename: ${e.message}`));
  };
  return (
    <input
      className="pviz-idea-title"
      value={title}
      onChange={(e) => setTitle(e.target.value)}
      onBlur={save}
      onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
    />
  );
}

/** Markdown note with edit / preview and autosave. */
function NoteEditor({ idea, notify }: { idea: Idea; notify: (m: string) => void }) {
  const [note, setNote] = useState(idea.note);
  const [preview, setPreview] = useState(idea.note.trim() !== "");
  // Last text sent to (or received from) the server: newer text from the server replaces
  // the local one only when there are no unsaved edits.
  const savedRef = useRef(idea.note);
  const timerRef = useRef<ReturnType<typeof setTimeout>>();
  const noteRef = useRef(note);
  noteRef.current = note;

  useEffect(() => {
    if (noteRef.current === savedRef.current) setNote(idea.note);
    savedRef.current = idea.note;
  }, [idea.note]);

  const save = () => {
    clearTimeout(timerRef.current);
    const text = noteRef.current;
    if (text === savedRef.current) return;
    savedRef.current = text;
    api.ideas.update(idea.id, { note: text }).catch((e) => notify(`Could not save the note: ${e.message}`));
  };
  // Flush when leaving the idea.
  useEffect(() => () => save(), []); // eslint-disable-line react-hooks/exhaustive-deps

  const html = useMemo(() => renderMarkdown(note), [note]);

  return (
    <div className="pviz-note">
      <div className="pviz-note-toolbar">
        <span className="pviz-hint">Markdown</span>
        <button className="pviz-small-button" onClick={() => setPreview((p) => !p)}>
          {preview ? "Edit" : "Preview"}
        </button>
      </div>
      {preview ? (
        note.trim() ? (
          <div className="pviz-markdown" dangerouslySetInnerHTML={{ __html: html }} onDoubleClick={() => setPreview(false)} />
        ) : (
          <p className="pviz-empty" onClick={() => setPreview(false)}>
            Empty note: click Edit to write.
          </p>
        )
      ) : (
        <textarea
          autoFocus={!idea.note}
          value={note}
          rows={12}
          placeholder={"What would you change and why?\n\n- Problems of the current design\n- Alternatives\n- Open questions"}
          onChange={(e) => {
            setNote(e.target.value);
            clearTimeout(timerRef.current);
            timerRef.current = setTimeout(save, NOTE_SAVE_DELAY_MS);
          }}
          onBlur={save}
        />
      )}
    </div>
  );
}

function YamlEditor({ idea, locked, notify }: { idea: Idea; locked: boolean; notify: (m: string) => void }) {
  const serverYaml = idea.fork?.yaml ?? "";
  const [text, setText] = useState(serverYaml);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const baseRef = useRef(serverYaml);
  const dirty = text !== baseRef.current;

  useEffect(() => {
    // Follow external changes (panels, canvas) unless the text is being edited.
    if (!dirty) setText(serverYaml);
    baseRef.current = serverYaml;
  }, [serverYaml]); // eslint-disable-line react-hooks/exhaustive-deps

  const save = async () => {
    setBusy(true);
    try {
      await api.ideas.setArchitecture(idea.id, { yaml: text });
      baseRef.current = text;
      setError(null);
      notify("Fork saved.");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pviz-note">
      <textarea
        className="pviz-yaml"
        value={text}
        rows={18}
        spellCheck={false}
        readOnly={locked}
        onChange={(e) => setText(e.target.value)}
      />
      {error && <p className="pviz-hint warning">{error}</p>}
      {!locked && (
        <div className="pviz-row">
          <button className="pviz-button primary" disabled={busy || !dirty} onClick={save}>
            Save
          </button>
          <button
            className="pviz-button"
            disabled={busy || !dirty}
            onClick={() => {
              setText(baseRef.current);
              setError(null);
            }}
          >
            Discard
          </button>
        </div>
      )}
    </div>
  );
}

function ConflictRow({
  conflict: c,
  disabled,
  onKeep,
  onTake,
}: {
  conflict: Conflict;
  disabled: boolean;
  onKeep: () => void;
  onTake: () => void;
}) {
  return (
    <li>
      <div>
        {c.kind} <code>{c.id}</code>
        {c.field && (
          <>
            {" "}
            · <b>{c.field}</b>
          </>
        )}
      </div>
      <div className="pviz-conflict-values">
        <span>
          mine: <code>{short(c.mine)}</code>
        </span>
        <span>
          main: <code>{short(c.theirs)}</code>
        </span>
      </div>
      <div className="pviz-row">
        <button className="pviz-small-button" disabled={disabled} onClick={onKeep}>
          Keep mine
        </button>
        <button className="pviz-small-button" disabled={disabled} onClick={onTake}>
          Take main's
        </button>
      </div>
    </li>
  );
}

function short(v: unknown) {
  if (v === null || v === undefined) return "(absent)";
  const s = typeof v === "string" ? v : JSON.stringify(v);
  return s.length > 80 ? `${s.slice(0, 77)}…` : s;
}

function formatDate(iso?: string) {
  if (!iso) return "";
  const d = new Date(iso);
  return isNaN(d.getTime())
    ? iso
    : d.toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}
