import { useEffect, useRef, useState } from "react";
import { api, type SymbolInfo } from "./api";
import { highlight, langForPath, tokenStyle, type Tokens } from "./highlight";
import { MarkdownView } from "./MarkdownView";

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
  /** Open the preview of another file (relative links of markdown files). */
  onNavigate?: (path: string) => void;
  theme: "light" | "dark";
}

const isMarkdown = (path: string) => /\.(md|markdown|mdx)$/i.test(path);

/**
 * Modal with a read-only preview of a project file and the outline of its symbols. Code is
 * syntax-highlighted; markdown files can be shown rendered or as source.
 */
export function FilePreview({ target, onClose, onOpen, onNavigate, theme }: Props) {
  const { path } = target;
  const [content, setContent] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [symbols, setSymbols] = useState<SymbolInfo[] | null>(null);
  const [range, setRange] = useState<[number, number] | null>(
    target.line ? [target.line, target.endLine ?? target.line] : null,
  );
  const [tokens, setTokens] = useState<Tokens | null>(null);
  const markdown = isMarkdown(path);
  // Markdown opens rendered, unless the preview was asked for a specific line.
  const [rendered, setRendered] = useState(markdown && !target.line);
  const [showOutline, setShowOutline] = useState(false);
  const showRendered = markdown && rendered && content !== null;
  const codeRef = useRef<HTMLPreElement>(null);
  const mdRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setContent(null);
    setNote(null);
    setSymbols(null);
    setTokens(null);
    setRendered(isMarkdown(path) && !target.line);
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

  // Colors arrive after the plain text, so that big files show up right away.
  useEffect(() => {
    if (content === null) return;
    let current = true;
    highlight(content, langForPath(path)).then((t) => current && setTokens(t));
    return () => {
      current = false;
    };
  }, [content, path]);

  // Scroll to the highlighted range once the content is there.
  useEffect(() => {
    if (!range || content === null) return;
    if (showRendered) {
      // The block that contains the line: the last one starting at or before it.
      const blocks = mdRef.current?.querySelectorAll<HTMLElement>("[data-line]") ?? [];
      let best: HTMLElement | undefined;
      for (const b of blocks) if (Number(b.dataset.line) <= range[0]) best = b;
      best?.scrollIntoView({ block: "start" });
      return;
    }
    const el = codeRef.current?.querySelector<HTMLElement>(`[data-line="${range[0]}"]`);
    el?.scrollIntoView({ block: "center" });
  }, [range, content, showRendered]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const lines = content?.split("\n") ?? [];
  const highlighted = (n: number) => range !== null && n >= range[0] && n <= range[1];

  return (
    <div className="pviz-modal-backdrop" onClick={onClose}>
      <div className={`pviz-modal pviz-preview ${showOutline ? "outline-open" : ""}`} onClick={(e) => e.stopPropagation()}>
        <header>
          <code title={path}>{path}</code>
          <div>
            {/* Narrow screens: the outline is a drawer over the code, opened from here. */}
            {symbols && symbols.length > 0 && (
              <button
                className={`pviz-small-button pviz-outline-toggle ${showOutline ? "active" : ""}`}
                onClick={() => setShowOutline((v) => !v)}
                aria-pressed={showOutline}
              >
                Outline
              </button>
            )}
            {markdown && (
              <div className="pviz-segmented" role="group" aria-label="View">
                <button className={rendered ? "active" : ""} onClick={() => setRendered(true)}>
                  Preview
                </button>
                <button className={rendered ? "" : "active"} onClick={() => setRendered(false)}>
                  Source
                </button>
              </div>
            )}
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
                  onClick={() => {
                    setRange([s.line, s.end_line]);
                    setShowOutline(false);
                  }}
                  onDoubleClick={() => onOpen(path, s.line)}
                  title={`${s.kind} · line ${s.line} (double-click to open in the editor)`}
                >
                  <span className={`pviz-kind kind-${s.kind}`}>{KIND_ICON[s.kind] ?? "·"}</span>
                  {s.name}
                </button>
              ))}
            </nav>
          )}
          {showRendered && (
            <MarkdownView
              path={path}
              content={content}
              theme={theme}
              containerRef={mdRef}
              onOpenLine={(line) => onOpen(path, line)}
              onNavigate={onNavigate}
            />
          )}
          {content !== null && !showRendered && (
            <pre className="pviz-code" ref={codeRef}>
              {lines.map((l, i) => (
                <div
                  key={i}
                  data-line={i + 1}
                  className={`pviz-code-line ${highlighted(i + 1) ? "highlight" : ""}`}
                  onDoubleClick={() => onOpen(path, i + 1)}
                >
                  <span className="pviz-line-no">{i + 1}</span>
                  <span>
                    {tokens?.[i]?.length
                      ? tokens[i].map((t, j) => (
                          <span key={j} className="pviz-tok" style={tokenStyle(t)}>
                            {t.content}
                          </span>
                        ))
                      : l || " "}
                  </span>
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
