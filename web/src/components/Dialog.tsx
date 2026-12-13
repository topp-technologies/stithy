import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { X } from "lucide-react";

/**
 * The buttons (and what they answer) at the end of a long dialog: they stay
 * in view at the bottom while the rest scrolls. The last thing in the dialog.
 */
export function DialogFooter({ children }: { children: ReactNode }) {
  return (
    <div className="sticky -bottom-5 z-10 -mx-5 -mb-5 flex flex-col gap-3 border-t border-line bg-panel px-5 py-3 max-sm:-bottom-[calc(env(safe-area-inset-bottom)+20px)] max-sm:-mb-[calc(env(safe-area-inset-bottom)+20px)] max-sm:pb-[calc(env(safe-area-inset-bottom)+12px)]">
      {children}
    </div>
  );
}

/** A modal sheet: centered on desktop, bottom sheet on phones. */
export function Dialog({
  open,
  onClose,
  title,
  children,
  wide,
  huge,
  headerActions,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  wide?: boolean;
  /** Room for a diff. */
  huge?: boolean;
  /** Beside the title, before Close (whose plugin it is). */
  headerActions?: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const pressedOutside = useRef(false);
  // The contents mount once the dialog is open: a field's autoFocus then takes the focus (in a
  // closed dialog it can't, and opening it gave the focus to the Close button instead).
  const [shown, setShown] = useState(false);

  useEffect(() => {
    const dialog = ref.current;

    if (!dialog) return;

    if (open && !dialog.open) dialog.showModal();

    if (!open && dialog.open) dialog.close();
    setShown(open);
  }, [open]);

  // On a touch screen a focused field brings up the keyboard, which covers half the sheet: only a
  // field that has to be filled in keeps the focus there (a title, feedback), an optional one doesn't.
  useEffect(() => {
    const dialog = ref.current;
    const field = document.activeElement;

    if (!shown || !dialog || !(field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement)) return;

    if (dialog.contains(field) && !field.required && window.matchMedia("(pointer: coarse)").matches) {
      field.blur();
      dialog.focus();
    }
  }, [shown]);

  return (
    <dialog
      ref={ref}
      tabIndex={-1}
      aria-labelledby={titleId}
      onClose={onClose}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      // A click on the backdrop closes it, but not one that began inside: a text
      // selection dragged out of a field ends on the backdrop too.
      onPointerDown={(e) => {
        pressedOutside.current = e.target === ref.current;
      }}
      onClick={(e) => {
        if (e.target === ref.current && pressedOutside.current) onClose();
      }}
      className={`m-0 mt-auto w-full max-w-none rounded-t-2xl outline-none border border-line-strong bg-panel p-0 text-fg backdrop:bg-black/60 sm:m-auto sm:rounded-2xl ${huge ? "sm:max-w-6xl" : wide ? "sm:max-w-2xl" : "sm:max-w-lg"}`}
    >
      {open && shown && (
        <div className="flex max-h-[85vh] flex-col">
          <header className="flex items-center gap-3 border-b border-line px-5 py-3.5">
            <h2 id={titleId} className="flex-1 text-[15px] font-semibold">
              {title}
            </h2>
            {headerActions}
            <button
              type="button"
              aria-label="Close"
              onClick={onClose}
              className="flex size-9 items-center justify-center rounded-lg text-subtle hover:bg-surface-2 hover:text-fg"
            >
              <X size={18} aria-hidden="true" />
            </button>
          </header>
          <div className={huge ? "flex min-h-0 flex-col overflow-auto pb-[env(safe-area-inset-bottom)]" : "min-h-0 overflow-auto p-5 pb-[calc(env(safe-area-inset-bottom)+20px)] sm:pb-5"}>
            {children}
          </div>
        </div>
      )}
    </dialog>
  );
}
