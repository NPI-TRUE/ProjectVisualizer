import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";

export interface ConfirmOptions {
  title: string;
  message: ReactNode;
  confirmLabel: string;
  /** Destructive action: red confirm button, and Cancel gets the focus. */
  danger?: boolean;
  onConfirm: () => void;
}

interface Props extends ConfirmOptions {
  onCancel: () => void;
}

/** Small modal asking to confirm an action, in place of the browser's confirm().
 *  Rendered in `.pviz-root` (theme variables) so a panel's stacking context does not trap it. */
export function ConfirmDialog({ title, message, confirmLabel, danger, onConfirm, onCancel }: Props) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    (danger ? cancelRef : confirmRef).current?.focus();
  }, [danger]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  return createPortal(
    <div className="pviz-modal-backdrop" onClick={onCancel}>
      <div
        className="pviz-modal pviz-dialog pviz-confirm-dialog"
        role="alertdialog"
        aria-modal="true"
        aria-label={title}
        onClick={(e) => e.stopPropagation()}
      >
        <header>
          <b>{title}</b>
          <button className="pviz-icon-button" onClick={onCancel} aria-label="Close">
            ×
          </button>
        </header>
        <div className="pviz-dialog-body">{message}</div>
        <footer>
          <button ref={cancelRef} className="pviz-button" onClick={onCancel}>
            Cancel
          </button>
          <button ref={confirmRef} className={`pviz-button ${danger ? "danger" : "primary"}`} onClick={onConfirm}>
            {confirmLabel}
          </button>
        </footer>
      </div>
    </div>,
    document.querySelector(".pviz-root") ?? document.body,
  );
}
