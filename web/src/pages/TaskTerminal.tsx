import { useCallback, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { getRouteApi, useNavigate } from "@tanstack/react-router";
import { ShieldCheck } from "lucide-react";

import { api, type TaskTerminalView } from "../api";
import { BackButton } from "../components/BackButton";
import { KeyBar, TerminalView } from "../components/TerminalView";
import { Button, ErrorText } from "../components/ui";
import { taskQuery, taskTerminalQuery, useCloseTerminal } from "../queries";
import { SshHint } from "./Session";

const route = getRouteApi("/app/p/$projectId/tasks/$taskId/terminals/$terminalId");

/** A terminal opened on a task: the account's shell in the task's worktree. */
export function TaskTerminalPage() {
  const { projectId, taskId, terminalId } = route.useParams();
  const task = useQuery(taskQuery(taskId));
  const detail = useQuery(taskTerminalQuery(taskId, terminalId));
  const close = useCloseTerminal(taskId);
  const navigate = useNavigate();

  const toTask = useCallback(
    () => void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId } }),
    [navigate, projectId, taskId],
  );


  const sendRef = useRef<((data: string) => void) | null>(null);
  const [ctrlArmed, setCtrlArmed] = useState(false);
  const ctrlRef = useRef({ armed: false, onUsed: () => {} });
  ctrlRef.current = { armed: ctrlArmed, onUsed: () => setCtrlArmed(false) };
  const sendKey = useCallback((seq: string) => sendRef.current?.(seq), []);

  const isEnded = useCallback(
    () => api<TaskTerminalView>(`/tasks/${taskId}/terminals/${terminalId}`).then((t) => t.ended_at !== null),
    [taskId, terminalId],
  );

  if (detail.error) {
    return (
      <div className="p-6">
        <ErrorText error={detail.error} />
      </div>
    );
  }

  const terminal = detail.data;

  if (!terminal) return <div className="p-6 text-subtle">Loading…</div>;
  const title = `Terminal ${terminal.number}`;
  const open = terminal.ended_at === null;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex min-h-13 flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-3 py-2 sm:px-5">
        <BackButton up={toTask} />
        <div className="flex min-w-0 flex-1 items-center gap-2.5">
          <h1 className="shrink-0 font-semibold">{title}</h1>
          {terminal.sandboxed && (
            <span title="It runs in the project's sandbox, as its agents do" className="inline-flex items-center gap-1 text-[12px] text-subtle">
              <ShieldCheck aria-hidden className="size-3.5" /> sandboxed
            </span>
          )}
          <span className="truncate text-[13px] text-subtle">
            {task.data ? `#${task.data.number} ${task.data.title}` : ""}
          </span>
        </div>
        {open ? (
          <Button
            variant="ghost"
            className="min-h-8 px-2.5 text-[13px] max-sm:min-h-10"
            disabled={close.isPending}
            onClick={() => close.mutate(terminal.id, { onSuccess: toTask })}
          >
            {close.isPending ? "Closing…" : "Close terminal"}
          </Button>
        ) : (
          <Button variant="ghost" className="min-h-8 px-2.5 text-[13px] max-sm:min-h-10" onClick={toTask}>
            Back to the task
          </Button>
        )}
      </header>
      <div className="flex min-h-0 flex-1 flex-col gap-2.5 p-2.5 sm:p-3.5">
        <ErrorText error={close.error} />
        <p className="text-[12px] text-subtle">
          <code className="font-mono text-fg-2">{terminal.cwd}</code> · When it closes, what it showed is kept on the
          task&apos;s timeline, and the assistant reads it in a workflow review to suggest steps for what you did by hand.
        </p>
        <div className="min-h-[120px] flex-1">
          {open ? (
            <TerminalView
              key={terminal.id}
              path={`/tasks/${taskId}/terminals/${terminalId}/ws`}
              isEnded={isEnded}
              endedText="The terminal closed. What it showed is on the task's timeline."
              onEnded={() => void detail.refetch()}
              sendRef={sendRef}
              ctrlRef={ctrlRef}
            />
          ) : (
            <div className="flex h-full items-center justify-center rounded-lg border border-line text-muted">
              The terminal closed. What it showed is on the task&apos;s timeline.
            </div>
          )}
        </div>
        {open && (
          <>
            <div className="sm:hidden">
              <KeyBar send={sendKey} ctrlArmed={ctrlArmed} onToggleCtrl={() => setCtrlArmed((v) => !v)} />
            </div>
            {terminal.attach_command && (
              <div className="max-sm:hidden">
                <SshHint command={terminal.attach_command} what="terminal" />
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}
