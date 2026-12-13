import { useEffect, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { SquareTerminal } from "lucide-react";

import { api, type CommandRun, type TaskDetail } from "../api";
import { took } from "../commands";
import { Button, ErrorText } from "./ui";

/** The workflow's commands running for the task, each with how long it has run and Stop. */
export function RunningCommands({ task }: { task: TaskDetail }) {
  const qc = useQueryClient();
  const [now, setNow] = useState(() => Date.now() / 1000);
  const running = task.commands;
  useEffect(() => {
    if (running.length === 0) return;
    const timer = setInterval(() => setNow(Date.now() / 1000), 1000);

    return () => clearInterval(timer);
  }, [running.length]);

  const stop = useMutation({
    mutationFn: (run: CommandRun) => api<CommandRun>(`/tasks/${task.id}/commands/${run.id}/stop`, { method: "POST" }),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["task", task.id] });
      void qc.invalidateQueries({ queryKey: ["story", task.id] });
    },
  });

  if (running.length === 0) return null;

  return (
    <section aria-label="Running commands" className="flex flex-col gap-1.5 border-b border-line px-3 py-2 sm:px-5">
      {running.map((run) => (
        <div key={run.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[13px]">
          <SquareTerminal size={14} aria-hidden="true" className="shrink-0 text-working" />
          <span className="min-w-0 flex-1">
            Running <span className="font-medium text-fg">“{run.name}”</span>
            <span className="text-subtle"> · {took(Math.max(0, Math.round(now - run.started_at)))}</span>
            <code className="ml-2 truncate font-mono text-[12px] text-subtle max-sm:hidden" title={run.command}>
              {run.command.split("\n")[0]}
            </code>
          </span>
          <Button
            variant="ghost"
            className="min-h-8 px-2.5 text-[13px] max-sm:min-h-10"
            disabled={stop.isPending && stop.variables?.id === run.id}
            onClick={() => stop.mutate(run)}
          >
            Stop
          </Button>
        </div>
      ))}
      <ErrorText error={stop.error} />
    </section>
  );
}
