import { useEffect, useState } from "react";
import { api, type Changeset, type CommitPlan } from "./api";

interface Props {
  cs: Changeset;
  onClose: () => void;
  onCommitted: (sha: string) => void;
}

/** What a porcelain code means, in a word. */
function codeLabel(code: string) {
  if (code === "??") return "new";
  if (code.includes("D")) return "deleted";
  if (code.includes("A")) return "added";
  return "modified";
}

/** Modal to commit the work of a completed proposal: message and files to include. */
export function CommitDialog({ cs, onClose, onCommitted }: Props) {
  const [plan, setPlan] = useState<CommitPlan | null>(null);
  const [message, setMessage] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api
      .commitPlan(cs.id)
      .then((p) => {
        setPlan(p);
        setMessage(p.message);
        setSelected(new Set(p.files.filter((f) => f.selected).map((f) => f.path)));
      })
      .catch((e) => setError(String(e instanceof Error ? e.message : e)));
  }, [cs.id]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy]);

  const toggle = (path: string) =>
    setSelected((s) => {
      const next = new Set(s);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const submit = async () => {
    if (!plan) return;
    setBusy(true);
    setError(null);
    try {
      // Keep the order of the list.
      const files = plan.files.map((f) => f.path).filter((p) => selected.has(p));
      const { sha } = await api.commit(cs.id, message, files);
      onCommitted(sha);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setBusy(false);
    }
  };

  // Totals of the selected files.
  const lines = { added: 0, removed: 0 };
  for (const f of plan?.files ?? []) {
    if (!selected.has(f.path)) continue;
    lines.added += f.added;
    lines.removed += f.removed;
  }

  const canCommit = !!plan && !busy && selected.size > 0 && message.trim().length > 0;

  return (
    <div className="pviz-modal-backdrop" onClick={() => !busy && onClose()}>
      <div className="pviz-modal pviz-dialog pviz-commit-dialog" onClick={(e) => e.stopPropagation()}>
        <header>
          <b>
            Commit <code>{cs.id}</code>
          </b>
          <button className="pviz-icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            ×
          </button>
        </header>
        <div className="pviz-dialog-body">
          {!plan && !error && <p className="pviz-empty">Reading git status…</p>}
          {plan && (
            <>
              <label>
                Message
                <textarea rows={5} value={message} onChange={(e) => setMessage(e.target.value)} />
              </label>
              <h3>
                Files ({selected.size} of {plan.files.length})
                <span className="pviz-commit-lines" title="Lines added and removed in the selected files">
                  <span className="added">+{lines.added}</span>
                  <span className="removed">−{lines.removed}</span>
                </span>
              </h3>
              {plan.files.length === 0 ? (
                <p className="pviz-empty">No uncommitted changes.</p>
              ) : (
                <ul className="pviz-commit-files">
                  {plan.files.map((f) => (
                    <li key={f.path} className={f.before ? "before" : undefined}>
                      <label>
                        <input type="checkbox" checked={selected.has(f.path)} onChange={() => toggle(f.path)} />
                        <span className={`pviz-commit-code ${codeLabel(f.code)}`}>{codeLabel(f.code)}</span>
                        <code title={f.path}>{f.path}</code>
                      </label>
                      {f.before && <span className="pviz-commit-before">modified before this proposal</span>}
                    </li>
                  ))}
                </ul>
              )}
              {plan.no_baseline && (
                <p className="pviz-hint warning">
                  pviz does not know which files were already modified before this proposal (it was implemented
                  without going through “in progress”): check the selection.
                </p>
              )}
              {plan.viz_unversioned && (
                <p className="pviz-hint">
                  <code>.viz/</code> is not versioned in this repo: its files are not selected.
                </p>
              )}
              <p className="pviz-hint">
                Only the selected files are committed; anything else you staged stays staged. Nothing is pushed.
              </p>
            </>
          )}
          {error && <p className="pviz-hint warning pviz-commit-error">{error}</p>}
        </div>
        <footer>
          <button className="pviz-button" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="pviz-button primary" disabled={!canCommit} onClick={submit}>
            {busy ? "Committing…" : "Commit"}
          </button>
        </footer>
      </div>
    </div>
  );
}
