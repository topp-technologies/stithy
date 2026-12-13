import { ShieldAlert, X } from "lucide-react";

import { ApiError, type MoveRefusal } from "../api";
import { Dialog } from "./Dialog";
import { ErrorText } from "./ui";

/** The gates' refusal an error carries, if it is one. */
export const refusalOf = (error: Error | null): MoveRefusal | undefined => (error instanceof ApiError ? error.refusal : undefined);

/**
 * A move the target state's gates refused: each gate with ✓ or ✕ and what it
 * said, and for a project owner "Move anyway" (noted on the timeline).
 */
export function RefusalNotice({ refusal, onForce, onDismiss, busy }: { refusal: MoveRefusal; onForce?: () => void; onDismiss?: () => void; busy?: boolean }) {
  return (
    <div role="alert" aria-label="Not moved" className="flex items-start gap-3 rounded-xl border border-[#6a4a1c] bg-[#2a2010] px-3.5 py-3">
      <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-[#3a2a14] text-[#e6c16a]">
        <ShieldAlert size={17} aria-hidden="true" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <b className="text-[14.5px] text-[#ffd27a]">
          It stays in {refusal.from}: {refusal.to}'s {refusal.gates.length === 1 ? "gate" : "gates"} said no
        </b>
        <ul className="flex flex-col gap-1" aria-label="Gates">
          {refusal.gates.map((g) => (
            <li key={g.node} className="flex items-baseline gap-2 [overflow-wrap:anywhere]">
              <span className={g.passed ? "text-[#6fcf8a]" : "text-[#ff8a80]"} aria-label={g.passed ? "passed" : "refused"}>
                {g.passed ? "✓" : "✕"}
              </span>
              <span className={g.passed ? "text-muted" : "text-fg"}>
                <b className="font-semibold text-fg-2">{g.name}</b>
                {g.reason && <span className={g.passed ? "" : "text-fg-2"}>: {g.reason}</span>}
              </span>
            </li>
          ))}
        </ul>
        {refusal.can_force && onForce && (
          <div className="mt-1 flex flex-wrap gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={onForce}
              title="Only project owners may; the timeline notes it"
              className="min-h-9 rounded-lg border border-dashed border-[#5a4a36] px-3 text-[13px] text-fg-2 hover:border-fg-2 hover:text-fg"
            >
              Move anyway (owners)
            </button>
          </div>
        )}
      </div>
      {onDismiss && (
        <button type="button" aria-label="Dismiss" onClick={onDismiss} className="grid size-8 shrink-0 place-items-center rounded-md text-muted hover:bg-surface-2 hover:text-fg">
          <X size={16} aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

/**
 * Where a press or move has no place of its own to say what went wrong (a
 * card on the board): a sheet, the gates' refusal or the error.
 */
export function ActionErrorDialog({ error, onForce, onClose, busy }: { error: Error | null; onForce?: () => void; onClose: () => void; busy?: boolean }) {
  const refusal = refusalOf(error);

  return (
    <Dialog open={!!error} onClose={onClose} title={refusal ? "Not moved" : "That didn't work"}>
      {refusal ? <RefusalNotice refusal={refusal} onForce={onForce} busy={busy} /> : <ErrorText error={error} />}
      {refusal && <p className="mt-3 text-[13px] text-subtle">It stays in {refusal.from} and waits for you.</p>}
    </Dialog>
  );
}
