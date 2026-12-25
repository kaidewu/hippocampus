import { useEffect, useId, useRef } from "react";
import { PrivacyButton } from "./PrivacyButton";

interface ConfirmDialogProps {
  open: boolean;
  title: string;
  body: string;
  confirmLabel: string;
  pending: boolean;
  error: string | null;
  onConfirm: () => void;
  onCancel: () => void;
}

export function ConfirmDialog({ open, title, body, confirmLabel, pending, error, onConfirm, onCancel }: ConfirmDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const titleId = useId();

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      dialog.showModal();
      cancel.current?.focus();
    }
    if (!open && dialog.open) dialog.close();
  }, [open]);

  return (
    <dialog ref={ref} className="confirm-dialog" aria-labelledby={titleId} onClose={onCancel}>
      <h1 id={titleId}>{title}</h1>
      <p>{body}</p>
      {error && <p role="alert" className="form-error">{error}</p>}
      <div className="dialog-actions">
        <PrivacyButton />
        <button ref={cancel} type="button" autoFocus onClick={onCancel}>Cancel</button>
        <button type="button" className="danger" disabled={pending} aria-busy={pending || undefined} onClick={onConfirm}>
          {confirmLabel}
        </button>
      </div>
    </dialog>
  );
}
