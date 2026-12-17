import { useEffect, useRef, useState } from "react";
import { api, type SymbolInfo } from "./api";

export interface PreviewTarget {
  path: string;
  /** Lines to highlight and scroll to (e.g. a linked symbol), 1-based inclusive. */
  line?: number;
  endLine?: number;
}

interface Props {
  target: PreviewTarget;
  onClose: () => void;
  onOpen: (path: string, line?: number) => void;
}

/** Modal with a read-only preview of a project file and the outline of its symbols. */
export function FilePreview({ target, onClose, onOpen }: Props) {
  const { path } = target;
  const [content, setContent] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [symbols, setSymbols] = useState<SymbolInfo[] | null>(null);
  const [range, setRange] = useState<[number, number] | null>(
    target.line ? [target.line, target.endLine ?? target.line] : null,
  );
  const codeRef = useRef<HTMLPreElement>(null);

  useEffect(() => {
    setContent(null);
    setNote(null);
    setSymbols(null);
    setRange(target.line ? [target.line, target.endLine ?? target.line] : null);
    api
      .file(path)
      .then((f) => {
        setContent(f.content);
        setNote(f.note ?? null);
      })
      .catch((e) => setNote(e.message));
    api
      .symbols(path)
      .then((r) => setSymbols(r.symbols))
      .catch(() => setSymbols(null));
  }, [path, target.line, target.endLine]);

  // Scroll to the highlighted range once the content is there.
  useEffect(() => {
    if (!range || content === null) return;
    const el = codeRef.current?.querySelector<HTMLElement>(`[data-line="${range[0]}"]`);
    el?.scrollIntoView({ block: "center" });
  }, [range, content]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const lines = content?.split("\n") ?? [];
  const highlighted = (n: number) => range !== null && n >= range[0] && n <= range[1];

  return (
    <div className="pviz-modal-backdrop" onClick={onClose}>
      <div className="pviz-modal" onClick={(e) => e.stopPropagation()}>
        <header>
          <code>{path}</code>
          <div>
            <button className="pviz-small-button" onClick={() => onOpen(path, range?.[0])}>
              Open in editor
            </button>
            <button className="pviz-icon-button" onClick={onClose} aria-label="Close">
              ×
            </button>
          </div>
        </header>
        {note && <p className="pviz-empty">{note}</p>}
        <div className="pviz-preview-body">
          {symbols && symbols.length > 0 && (
            <nav className="pviz-outline" aria-label="Symbols">
              {symbols.map((s, i) => (
                <button
                  key={i}
                  className={`pviz-outline-item ${s.parent ? "nested" : ""} ${range?.[0] === s.line ? "active" : ""}`}
                  onClick={() => setRange([s.line, s.end_line])}
                  onDoubleClick={() => onOpen(path, s.line)}
                  title={`${s.kind} · line ${s.line} (double-click to open in the editor)`}
                >
                  <span className={`pviz-kind kind-${s.kind}`}>{KIND_ICON[s.kind] ?? "·"}</span>
                  {s.name}
                </button>
              ))}
            </nav>
          )}
          {content !== null && (
            <pre className="pviz-code" ref={codeRef}>
              {lines.map((l, i) => (
                <div
                  key={i}
                  data-line={i + 1}
                  className={`pviz-code-line ${highlighted(i + 1) ? "highlight" : ""}`}
                  onDoubleClick={() => onOpen(path, i + 1)}
                >
                  <span className="pviz-line-no">{i + 1}</span>
                  <span>{l || " "}</span>
                </div>
              ))}
            </pre>
          )}
        </div>
      </div>
    </div>
  );
}

const KIND_ICON: Record<string, string> = {
  function: "ƒ",
  method: "m",
  class: "C",
  struct: "S",
  enum: "E",
  trait: "T",
  interface: "I",
  type: "t",
  const: "c",
  module: "M",
  macro: "!",
};
