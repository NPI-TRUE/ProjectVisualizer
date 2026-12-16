import { useState } from "react";
import type { Changeset, Operation, Snapshot } from "./api";
import { MARK_STYLE, STATUS_LABEL } from "./diagram";

interface Props {
  project: Snapshot;
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onReview: (id: string, decision: "approve" | "reject", note: string) => Promise<void>;
}

const APPROVAL_LABEL = {
  always: "Ogni proposta va approvata prima dell'implementazione.",
  optional: "L'agent può procedere senza attendere l'approvazione.",
  never: "Le proposte sono approvate automaticamente.",
} as const;

/** Right sidebar listing the changesets, with approve / reject. */
export function ProposalsPanel({ project, onClose, onSelectComponent, onReview }: Props) {
  const all = [...project.changesets].reverse();
  const toReview = all.filter((c) => c.status === "pending" || c.status === "draft");
  const active = all.filter((c) => c.status === "approved" || c.status === "in_progress");
  const history = all.filter((c) => c.status === "done" || c.status === "rejected");
  const approval = project.config?.approval ?? "always";

  return (
    <aside className="pviz-panel">
      <header>
        <div>
          <h2>Proposte</h2>
          <p className="pviz-approval">{APPROVAL_LABEL[approval]}</p>
        </div>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Chiudi">
          ×
        </button>
      </header>

      {all.length === 0 && (
        <p className="pviz-empty">
          Nessuna proposta. Quando descrivi un cambiamento all'agent, la proposta compare qui e nel diagramma.
        </p>
      )}

      {toReview.length > 0 && (
        <section>
          <h3>Da approvare</h3>
          {toReview.map((c) => (
            <ChangesetCard key={c.id} cs={c} onSelectComponent={onSelectComponent} onReview={onReview} />
          ))}
        </section>
      )}

      {active.length > 0 && (
        <section>
          <h3>In lavorazione</h3>
          {active.map((c) => (
            <ChangesetCard key={c.id} cs={c} onSelectComponent={onSelectComponent} />
          ))}
        </section>
      )}

      {history.length > 0 && (
        <section>
          <details>
            <summary>
              <h3>Storico ({history.length})</h3>
            </summary>
            {history.map((c) => (
              <ChangesetCard key={c.id} cs={c} onSelectComponent={onSelectComponent} compact />
            ))}
          </details>
        </section>
      )}
    </aside>
  );
}

function ChangesetCard({
  cs,
  onSelectComponent,
  onReview,
  compact,
}: {
  cs: Changeset;
  onSelectComponent: (id: string) => void;
  onReview?: Props["onReview"];
  compact?: boolean;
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
    <div className={`pviz-cs status-${cs.status}`}>
      <div className="pviz-cs-head">
        <span className="pviz-cs-title">{cs.title}</span>
        <span className={`pviz-status status-${cs.status}`}>{STATUS_LABEL[cs.status]}</span>
      </div>
      <div className="pviz-cs-meta">
        <code>{cs.id}</code>
        {cs.origin === "canvas" ? " · disegnata sul canvas" : cs.author ? ` · ${cs.author}` : ""}
        {cs.created && ` · ${formatDate(cs.created)}`}
      </div>
      {!compact && cs.note && <p className="pviz-cs-note">{cs.note}</p>}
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
          {cs.review.decision === "approve" ? "Approvata" : "Rifiutata"}: “{cs.review.note}”
        </p>
      )}
      {onReview && (
        <div className="pviz-cs-actions">
          <textarea
            placeholder="Commento per l'agent (opzionale)"
            value={note}
            onChange={(e) => setNote(e.target.value)}
            rows={2}
          />
          <div>
            <button className="pviz-button primary" disabled={busy} onClick={() => review("approve")}>
              Approva
            </button>
            <button className="pviz-button" disabled={busy} onClick={() => review("reject")}>
              Rifiuta
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function OperationRow({ op, onSelectComponent }: { op: Operation; onSelectComponent: (id: string) => void }) {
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
          {sign("added")} componente {comp(op.component.id)}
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
          {sign("removed")} componente {comp(op.id)}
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
          {sign("added")} gruppo “{op.group.label ?? op.group.id}”
        </>
      );
    case "remove_group":
      return (
        <>
          {sign("removed")} gruppo {op.id}
        </>
      );
  }
}

function formatDate(iso: string) {
  const d = new Date(iso);
  return isNaN(d.getTime())
    ? iso
    : d.toLocaleString("it-IT", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}
