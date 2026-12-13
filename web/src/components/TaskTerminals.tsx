import { useEffect, useState } from "react";
import { Link } from "@tanstack/react-router";
import { ShieldCheck, SquareTerminal } from "lucide-react";

import type { TaskDetail } from "../api";
import { took } from "../commands";
import { useActorName } from "../models";
import { useCloseTerminal } from "../queries";
import { Button, ErrorText } from "./ui";

/** The task's open terminals, each with who opened it, for how long, Open and Close. */
export function TaskTerminals({ projectId, task }: { projectId: string; task: TaskDetail }) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  const open = task.terminals;
  const close = useCloseTerminal(task.id);
  const actorName = useActorName(projectId);
  useEffect(() => {
    if (open.length === 0) return;
    const timer = setInterval(() => setNow(Date.now() / 1000), 15_000);

    return () => clearInterval(timer);
  }, [open.length]);

  if (open.length === 0) return null;

  return (
    <section aria-label="Open terminals" className="flex flex-col gap-1.5 border-b border-line px-3 py-2 sm:px-5">
      {open.map((t) => (
        <div key={t.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[13px]">
          <SquareTerminal size={14} aria-hidden="true" className="shrink-0 text-accent" />
          <span className="min-w-0 flex-1">
            <span className="font-medium text-fg">Terminal {t.number}</span>
            {t.sandboxed && <ShieldCheck aria-label="sandboxed" className="ml-1 inline size-3.5 align-[-2px] text-subtle" />}
            <span className="text-subtle">
              {" "}
              · {actorName(t.opened_by)} · open {took(Math.max(0, Math.round(now - t.started_at)))}
            </span>
          </span>
          <Link
            to="/p/$projectId/tasks/$taskId/terminals/$terminalId"
            params={{ projectId, taskId: task.id, terminalId: t.id }}
            className="flex min-h-8 items-center rounded-md px-2.5 text-[13px] text-accent hover:bg-surface-2 max-sm:min-h-10"
          >
            Open
          </Link>
          <Button
            variant="ghost"
            className="min-h-8 px-2.5 text-[13px] max-sm:min-h-10"
            disabled={close.isPending && close.variables === t.id}
            onClick={() => close.mutate(t.id)}
          >
            Close
          </Button>
        </div>
      ))}
      <ErrorText error={close.error} />
    </section>
  );
}
