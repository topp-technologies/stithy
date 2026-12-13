import { ArrowLeft } from "lucide-react";

import { useCanGoBackInPanel } from "./SidePanel";

/**
 * Up one level: to the page this one belongs to (a task's board, a session's
 * task, a setting's list), wherever the user came from. `up` navigates there.
 */
export function BackButton({ up, className }: { up: () => void; className?: string }) {
  // The first page of a side panel is closed with its "×".
  if (!useCanGoBackInPanel()) return null;

  return (
    <button
      type="button"
      onClick={up}
      aria-label="Back"
      title="Up to the page this one belongs to"
      className={
        "flex size-9 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg " + (className ?? "")
      }
    >
      <ArrowLeft size={18} aria-hidden="true" />
    </button>
  );
}
