import { useEffect, useState } from "react";
import { api } from "./api";

interface Props {
  path: string;
  onClose: () => void;
  onOpen: (path: string, line?: number) => void;
}

/** Modal with a read-only preview of a project file. */
export function FilePreview({ path, onClose, onOpen }: Props) {
  const [content, setContent] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    setContent(null);
    setNote(null);
    api
      .file(path)
      .then((f) => {
        setContent(f.content);
        setNote(f.note ?? null);
      })
      .catch((e) => setNote(e.message));
  }, [path]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const lines = content?.split("\n") ?? [];

  return (
    <div className="pviz-modal-backdrop" onClick={onClose}>
      <div className="pviz-modal" onClick={(e) => e.stopPropagation()}>
        <header>
          <code>{path}</code>
          <div>
            <button className="pviz-small-button" onClick={() => onOpen(path)}>
              Apri nell'editor
            </button>
            <button className="pviz-icon-button" onClick={onClose} aria-label="Chiudi">
              ×
            </button>
          </div>
        </header>
        {note && <p className="pviz-empty">{note}</p>}
        {content !== null && (
          <pre className="pviz-code">
            {lines.map((l, i) => (
              <div key={i} className="pviz-code-line" onDoubleClick={() => onOpen(path, i + 1)}>
                <span className="pviz-line-no">{i + 1}</span>
                <span>{l || " "}</span>
              </div>
            ))}
          </pre>
        )}
      </div>
    </div>
  );
}
