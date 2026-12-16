import type { Component, Snapshot } from "./api";
import { MARK_STYLE, STATUS_LABEL } from "./diagram";

interface Props {
  component: Component;
  project: Snapshot;
  onClose: () => void;
  onSelectComponent: (id: string) => void;
  onPreview: (path: string) => void;
  onOpen: (path: string, line?: number) => void;
  onShowProposals: () => void;
}

/** Right sidebar with the details of the selected component. */
export function ComponentPanel({
  component,
  project,
  onClose,
  onSelectComponent,
  onPreview,
  onOpen,
  onShowProposals,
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
            {group && <span className="pviz-tag muted">{group.label ?? group.id}</span>}
          </div>
        </div>
        <button className="pviz-icon-button" onClick={onClose} aria-label="Chiudi">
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
          nella proposta <code>{mark.changeset}</code> ({STATUS_LABEL[mark.status]})
          {markCs && <div className="pviz-mark-title">{markCs.title}</div>}
          {mark.fields && mark.fields.length > 0 && (
            <div className="pviz-mark-title">Campi modificati: {mark.fields.join(", ")}</div>
          )}
        </button>
      )}

      {component.description && <p className="pviz-description">{component.description}</p>}

      <section>
        <h3>File</h3>
        {files.length === 0 && <p className="pviz-empty">Nessun file collegato.</p>}
        <ul className="pviz-files">
          {files.map((f) => (
            <li key={f.pattern + (f.symbol ?? "")}>
              {f.matches.length === 0 ? (
                <div className="pviz-file broken" title="Nessun file corrisponde">
                  ⚠ {f.pattern}
                  {f.symbol && <span className="pviz-symbol">::{f.symbol}</span>}
                </div>
              ) : f.matches.length === 1 && f.matches[0] === f.pattern ? (
                <FileRow path={f.pattern} symbol={f.symbol} onPreview={onPreview} onOpen={onOpen} />
              ) : (
                <>
                  <div className="pviz-glob">
                    {f.pattern} <span className="pviz-count">{f.matches.length}</span>
                  </div>
                  <ul>
                    {f.matches.map((m) => (
                      <li key={m}>
                        <FileRow path={m} symbol={f.symbol} onPreview={onPreview} onOpen={onOpen} />
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </li>
          ))}
        </ul>
      </section>

      {(incoming.length > 0 || outgoing.length > 0) && (
        <section>
          <h3>Collegamenti</h3>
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
          <h3>Esperimenti</h3>
          {component.runs && (
            <p>
              Run: <code>{component.runs}</code>
            </p>
          )}
          {component.metrics && component.metrics.length > 0 && (
            <p>
              Metriche: {component.metrics.map((m) => <code key={m}>{m}</code>)}
            </p>
          )}
          <p className="pviz-empty">I grafici dei run arriveranno con l'integrazione W&amp;B.</p>
        </section>
      )}

      {component.origin && (
        <p className="pviz-origin">
          Introdotto da <code>{component.origin}</code>
        </p>
      )}
    </aside>
  );
}

function FileRow({
  path,
  symbol,
  onPreview,
  onOpen,
}: {
  path: string;
  symbol: string | null;
  onPreview: (p: string) => void;
  onOpen: (p: string) => void;
}) {
  return (
    <div className="pviz-file">
      <button className="pviz-file-name" onClick={() => onPreview(path)} title="Anteprima">
        {path}
        {symbol && <span className="pviz-symbol">::{symbol}</span>}
      </button>
      <button className="pviz-small-button" onClick={() => onOpen(path)} title="Apri nell'editor">
        Apri
      </button>
    </div>
  );
}
