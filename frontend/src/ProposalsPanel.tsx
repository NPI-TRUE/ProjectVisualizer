import { useCallback, useEffect, useState } from "react";
import type { Changeset, CommitState, Operation, Snapshot } from "./api";
import { CommitDialog } from "./CommitDialog";
import { copyText } from "./ComponentPanel";
import { MARK_STYLE, STATUS_LABEL } from "./diagram";

interface Props {
  project: Snapshot;
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onReview: (id: string, decision: "approve" | "reject", note: string) => Promise<void>;
}

const APPROVAL_LABEL = {
  always: "Every proposal must be approved before it is implemented.",
  optional: "The agent may proceed without waiting for approval.",
  never: "Proposals are approved automatically.",
} as const;

/**
 * Ids of the "Ready to commit" cards the user hid. A view preference, so it lives in the
 * browser (per project root), not in the changeset files that end up in git.
 */
function useHiddenCommits(root: string) {
  const key = `pviz:hidden-commits:${root}`;
  const read = useCallback((): Set<string> => {
    try {
      const v: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
      return new Set(Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
    } catch {
      return new Set();
    }
  }, [key]);
  const [hidden, setHidden] = useState<Set<string>>(read);
  useEffect(() => setHidden(read()), [read]);
  const save = useCallback(
    (next: Set<string>) => {
      setHidden(next);
      try {
        if (next.size) localStorage.setItem(key, JSON.stringify([...next]));
        else localStorage.removeItem(key);
      } catch {
        /* storage unavailable: hidden for this session only */
      }
    },
    [key],
  );
  return [hidden, save] as const;
}

/** Right sidebar listing the changesets, with approve / reject. */
export function ProposalsPanel({ project, onClose, onSelectComponent, onReview }: Props) {
  const all = [...project.changesets].reverse();
  const toReview = all.filter((c) => c.status === "pending" || c.status === "draft");
  const active = all.filter((c) => c.status === "approved" || c.status === "in_progress");
  const commits = project.commits ?? {};
  const uncommitted = (c: Changeset) => c.status === "done" && commits[c.id]?.state === "uncommitted";
  const toCommit = all.filter(uncommitted);
  const history = all.filter((c) => (c.status === "done" && !uncommitted(c)) || c.status === "rejected");
  const approval = project.config?.approval ?? "always";
  const [committing, setCommitting] = useState<Changeset | null>(null);
  const [lastCommit, setLastCommit] = useState<{ id: string; sha: string } | null>(null);
  const [hidden, setHidden] = useHiddenCommits(project.root);
  const [showHidden, setShowHidden] = useState(false);
  const hiddenCount = toCommit.filter((c) => hidden.has(c.id)).length;
  const setCardHidden = (id: string, hide: boolean) => {
    const next = new Set(hidden);
    if (hide) next.add(id);
    else next.delete(id);
    setHidden(next);
  };

  // Forget hidden ids once their proposal is committed: they are in the history now.
  useEffect(() => {
    const committed = [...hidden].filter((id) => commits[id]?.state === "committed");
    if (committed.length) setHidden(new Set([...hidden].filter((id) => !committed.includes(id))));
  }, [hidden, commits, setHidden]);

  return (
    <aside className="pviz-panel pviz-proposals-panel">
      <header>
        <div>
          <h2>Proposals</h2>
          <p className="pviz-approval">{APPROVAL_LABEL[approval]}</p>
        </div>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
          ×
        </button>
      </header>

      {all.length === 0 && (
        <p className="pviz-empty">
          No proposals. When you describe a change to the agent, the proposal shows up here and in the diagram.
        </p>
      )}

      {toReview.length > 0 && (
        <section>
          <h3>To review</h3>
          {toReview.map((c) => (
            <ChangesetCard key={c.id} cs={c} onSelectComponent={onSelectComponent} onReview={onReview} />
          ))}
        </section>
      )}

      {active.length > 0 && (
        <section>
          <h3>In progress</h3>
          {active.map((c) => (
            <ChangesetCard key={c.id} cs={c} onSelectComponent={onSelectComponent} />
          ))}
        </section>
      )}

      {toCommit.length > 0 && (
        <section>
          <h3>Ready to commit</h3>
          {toCommit
            .filter((c) => showHidden || !hidden.has(c.id))
            .map((c) => (
              <ChangesetCard
                key={c.id}
                cs={c}
                onSelectComponent={onSelectComponent}
                compact
                onCommit={() => setCommitting(c)}
                hidden={hidden.has(c.id)}
                onToggleHidden={() => setCardHidden(c.id, !hidden.has(c.id))}
              />
            ))}
          {hiddenCount > 0 && (
            <div className="pviz-hidden-toggle">
              <button className="pviz-ghost-button" onClick={() => setShowHidden((v) => !v)}>
                <EyeIcon off={showHidden} />
                {showHidden ? `Hide ${hiddenCount} again` : `Show ${hiddenCount} hidden`}
              </button>
            </div>
          )}
        </section>
      )}

      {lastCommit && (
        <p className="pviz-hint">
          Committed <code>{lastCommit.id}</code> as <code>{lastCommit.sha}</code>.
        </p>
      )}

      {history.length > 0 && (
        <section>
          <details>
            <summary>
              <h3>History ({history.length})</h3>
            </summary>
            {history.map((c) => (
              <ChangesetCard
                key={c.id}
                cs={c}
                onSelectComponent={onSelectComponent}
                compact
                commit={commits[c.id]}
                history
              />
            ))}
          </details>
        </section>
      )}

      {committing && (
        <CommitDialog
          cs={committing}
          onClose={() => setCommitting(null)}
          onCommitted={(sha) => {
            setLastCommit({ id: committing.id, sha });
            setCommitting(null);
          }}
        />
      )}
    </aside>
  );
}

function ChangesetCard({
  cs,
  onSelectComponent,
  onReview,
  compact,
  onCommit,
  commit,
  hidden,
  onToggleHidden,
  history,
}: {
  cs: Changeset;
  onSelectComponent: (id: string) => void;
  onReview?: Props["onReview"];
  compact?: boolean;
  /** Completed but not committed: shows the Commit button. */
  onCommit?: () => void;
  commit?: CommitState;
  /** Ready to commit, hidden by the user (shown only on request). */
  hidden?: boolean;
  onToggleHidden?: () => void;
  /** A past proposal (History): shows the button that copies a recap prompt for the agent. */
  history?: boolean;
}) {
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const review = async (decision: "approve" | "reject") => {
    if (!onReview) return;
    setBusy(true);
    try {
      await onReview(cs.id, decision, note);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={`pviz-cs status-${cs.status}${hidden ? " hidden-card" : ""}`}>
      <div className="pviz-cs-head">
        <span className="pviz-cs-title">{cs.title}</span>
        <span className={`pviz-status status-${cs.status}`}>{STATUS_LABEL[cs.status]}</span>
      </div>
      <div className="pviz-cs-meta">
        <code>{cs.id}</code>
        {cs.origin === "canvas"
          ? " · drawn on the canvas"
          : cs.origin === "idea"
            ? ` · from idea ${cs.idea ?? ""}`
            : cs.author
              ? ` · ${cs.author}`
              : ""}
        {cs.created && ` · ${formatDate(cs.created)}`}
        {commit?.state === "committed" && (
          <>
            {" · commit "}
            <code className="pviz-sha">{commit.sha}</code>
          </>
        )}
      </div>
      {!compact && cs.note && <p className="pviz-cs-note">{cs.note}</p>}
      {cs.origin === "canvas" && cs.status === "draft" && (
        <p className="pviz-hint">
          Ask your agent to “implement the proposals”: it completes ids, kinds and files, then submits it for
          approval.
        </p>
      )}
      {!compact && (
        <ul className="pviz-ops">
          {cs.operations.map((op, i) => (
            <li key={i}>
              <OperationRow op={op} onSelectComponent={onSelectComponent} />
            </li>
          ))}
        </ul>
      )}
      {cs.review?.note && (
        <p className="pviz-cs-review">
          {cs.review.decision === "approve" ? "Approved" : "Rejected"}: “{cs.review.note}”
        </p>
      )}
      {history && (
        <div className="pviz-cs-footer">
          <CopyPromptButton cs={cs} commit={commit} />
        </div>
      )}
      {onCommit && (
        <div className="pviz-cs-commit">
          <button className="pviz-button primary" onClick={onCommit}>
            Commit…
          </button>
          <span className="pviz-hint">Not committed yet.</span>
          {onToggleHidden && (
            <button
              className="pviz-ghost-button pviz-cs-hide"
              onClick={onToggleHidden}
              title={hidden ? "Show this card again" : "Hide this card (you can show it again below)"}
            >
              <EyeIcon off={!hidden} />
              {hidden ? "Unhide" : "Hide"}
            </button>
          )}
        </div>
      )}
      {onReview && (
        <div className="pviz-cs-actions">
          <textarea
            placeholder="Comment for the agent (optional)"
            value={note}
            onChange={(e) => setNote(e.target.value)}
            rows={2}
          />
          <div>
            <button className="pviz-button primary" disabled={busy} onClick={() => review("approve")}>
              Approve
            </button>
            <button className="pviz-button" disabled={busy} onClick={() => review("reject")}>
              Reject
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/**
 * Copies a prompt that tells the agent what was done in a past proposal, so a new chat can pick
 * up from there. Same feedback as "Copy ref": the label turns into "Copied ✓" for a moment.
 */
function CopyPromptButton({ cs, commit }: { cs: Changeset; commit?: CommitState }) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  useEffect(() => {
    if (state === "idle") return;
    const t = setTimeout(() => setState("idle"), 1500);
    return () => clearTimeout(t);
  }, [state]);
  return (
    <button
      className="pviz-ghost-button"
      onClick={() => copyText(recapPrompt(cs, commit)).then(() => setState("copied"), () => setState("failed"))}
      title="Copy a prompt that describes what was done in this proposal: paste it in the chat with your agent"
    >
      <CopyIcon />
      {state === "copied" ? "Copied ✓" : state === "failed" ? "Copy failed" : "Copy prompt"}
    </button>
  );
}

/** Prompt for the agent describing a past proposal: what it changed, where to find the details. */
function recapPrompt(cs: Changeset, commit?: CommitState): string {
  const done = cs.status === "done";
  const when = cs.updated ?? cs.created;
  const lines = [
    `Context: the pviz proposal ${cs.id} “${cs.title}” ${done ? "was implemented" : "was rejected and not implemented"}` +
      (when ? ` (${formatDate(when)})` : "") +
      ".",
  ];
  if (commit?.state === "committed") lines.push(`The code is in commit ${commit.sha}.`);
  else if (commit?.state === "uncommitted") lines.push("The changes are not committed yet.");
  if (cs.idea) lines.push(`It came from the pviz idea ${cs.idea}.`);
  if (cs.note) lines.push("", "Description:", cs.note.trim());
  if (cs.operations.length) {
    lines.push("", done ? "Changes to the architecture:" : "Proposed changes to the architecture:");
    for (const op of cs.operations) lines.push(`- ${operationText(op)}`);
  }
  if (cs.review?.note) lines.push("", `Review (${cs.review.decision === "approve" ? "approved" : "rejected"}): “${cs.review.note}”`);
  lines.push(
    "",
    `Read it with the pviz tool get_changeset (id ${cs.id})` +
      (commit?.state === "committed" ? ` and look at the diff of commit ${commit.sha}` : "") +
      (done ? " to see what was done, then wait for my next request." : " to see what was proposed, then wait for my next request."),
  );
  return lines.join("\n");
}

/** One operation as plain text, for prompts (the panel renders it with OperationRow). */
function operationText(op: Operation): string {
  switch (op.op) {
    case "add_component": {
      const { id, label } = op.component;
      return `added component ${id}${label && label !== id ? ` “${label}”` : ""}`;
    }
    case "modify_component":
      return `modified component ${op.id}: ${Object.keys(op.set).join(", ")}`;
    case "remove_component":
      return `removed component ${op.id}`;
    case "add_edge":
      return `added edge ${op.edge.from} → ${op.edge.to}${op.edge.label ? ` (${op.edge.label})` : ""}`;
    case "remove_edge":
      return `removed edge ${op.edge.from} → ${op.edge.to}`;
    case "add_group":
      return `added group “${op.group.label ?? op.group.id}”`;
    case "modify_group":
      return `modified group ${op.id}: label${op.set.label ? ` “${op.set.label}”` : " removed"}`;
    case "remove_group":
      return `removed group ${op.id}`;
  }
}

/** Two overlapping sheets, drawn with the current text color. */
function CopyIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <rect x="9" y="9" width="12" height="12" rx="2" />
      <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
    </svg>
  );
}

/** Eye (or crossed-out eye) icon, drawn with the current text color. */
function EyeIcon({ off }: { off?: boolean }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      {off ? (
        <>
          <path d="M10.7 5.1A10.4 10.4 0 0 1 12 5c6.5 0 10 7 10 7a17.6 17.6 0 0 1-2.7 3.6" />
          <path d="M6.6 6.6A17.4 17.4 0 0 0 2 12s3.5 7 10 7a9.7 9.7 0 0 0 5.4-1.6" />
          <path d="M9.9 9.9a3 3 0 0 0 4.2 4.2" />
          <path d="m2 2 20 20" />
        </>
      ) : (
        <>
          <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z" />
          <circle cx="12" cy="12" r="3" />
        </>
      )}
    </svg>
  );
}

export function OperationRow({ op, onSelectComponent }: { op: Operation; onSelectComponent: (id: string) => void }) {
  const comp = (id: string) => (
    <button className="pviz-link" onClick={() => onSelectComponent(id)}>
      {id}
    </button>
  );
  const sign = (state: keyof typeof MARK_STYLE) => (
    <span className="pviz-op-sign" style={{ color: MARK_STYLE[state].color }}>
      {MARK_STYLE[state].symbol}
    </span>
  );
  switch (op.op) {
    case "add_component":
      return (
        <>
          {sign("added")} component {comp(op.component.id)}
          {op.component.label && op.component.label !== op.component.id && ` “${op.component.label}”`}
        </>
      );
    case "modify_component":
      return (
        <>
          {sign("modified")} {comp(op.id)}: {Object.keys(op.set).join(", ")}
        </>
      );
    case "remove_component":
      return (
        <>
          {sign("removed")} component {comp(op.id)}
        </>
      );
    case "add_edge":
      return (
        <>
          {sign("added")} {comp(op.edge.from)} → {comp(op.edge.to)}
          {op.edge.label && <span className="pviz-edge-label"> {op.edge.label}</span>}
        </>
      );
    case "remove_edge":
      return (
        <>
          {sign("removed")} {comp(op.edge.from)} → {comp(op.edge.to)}
        </>
      );
    case "add_group":
      return (
        <>
          {sign("added")} group “{op.group.label ?? op.group.id}”
        </>
      );
    case "modify_group":
      return (
        <>
          {sign("modified")} group {op.id}: label{op.set.label ? ` “${op.set.label}”` : " removed"}
        </>
      );
    case "remove_group":
      return (
        <>
          {sign("removed")} group {op.id}
        </>
      );
  }
}

function formatDate(iso: string) {
  const d = new Date(iso);
  return isNaN(d.getTime())
    ? iso
    : d.toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}
