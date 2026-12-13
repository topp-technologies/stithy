import type { ReactNode } from "react";

import { Dialog } from "./Dialog";
import { Button, ErrorText } from "./ui";

/**
 * Asks before deleting something, listing what goes with it. The server says
 * why when it can't (e.g. someone else's running agent): shown here.
 */
export function ConfirmDelete({
  open,
  title,
  goes,
  stays,
  confirm,
  pending,
  error,
  onConfirm,
  onClose,
}: {
  open: boolean;
  title: string;
  /** What is deleted with it, one line each. */
  goes: ReactNode[];
  /** What is kept, e.g. the files on disk. */
  stays?: string;
  confirm: string;
  pending: boolean;
  error: Error | null;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Dialog open={open} onClose={onClose} title={title}>
      <div className="flex flex-col gap-3 text-[13.5px]">
        {goes.length > 0 && <p className="text-subtle">Deleted with it:</p>}
        {goes.length > 0 && (
          <ul className="flex list-disc flex-col gap-1 pl-5 text-fg-2" aria-label="Deleted with it">
            {goes.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        )}
        {stays && <p className="text-subtle">{stays}</p>}
        <ErrorText error={error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="danger" disabled={pending} onClick={onConfirm}>
            {confirm}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

/** "3 sessions (1 running agent is stopped)". */
export function sessionsLine(sessions: { state: string }[]): string | null {
  if (sessions.length === 0) return null;
  const running = sessions.filter((s) => s.state !== "exited").length;
  const count = sessions.length === 1 ? "its session" : `its ${sessions.length} sessions`;

  if (running === 0) return count;

  return `${count} (${running === 1 ? "the running agent is" : `${running} running agents are`} stopped first)`;
}
