import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { X } from "lucide-react";

import type { Board } from "../api";
import { Markdown } from "../components/Markdown";
import { timeAgo } from "../components/ui";
import { taskDocumentQuery, taskQuery } from "../queries";
import { whereOf, type Placed } from "../turn";
import { usePress } from "./WhoseTurn";

/**
 * "Go through them": one task that waits for you at a time, full screen, with what it asks
 * (its newest document: the plan, the summary) and its buttons, and Later, until nothing waits.
 * The queue is the one at opening; a task that moved on meanwhile is skipped.
 */
export function FocusQueue({ projectId, board, queue, working, onClose }: { projectId: string; board: Board; queue: Placed[]; working: number; onClose: () => void }) {
  const [ids] = useState(() => queue.map((p) => p.task.id));
  const [at, setAt] = useState(0);
  const { press, busy, dialog } = usePress();
  const current = queue.find((p) => p.task.id === ids[at]);
  const later = () => setAt((i) => i + 1);
  // Put off with Later and still waiting, at the end.
  const left = ids.filter((id) => queue.some((p) => p.task.id === id)).length;

  // A task that is no longer anyone's turn (pressed here, or elsewhere) is passed.
  useEffect(() => {
    if (at < ids.length && !current) later();
  }, [at, ids.length, current]);

  useEffect(() => {
    const close = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", close);

    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  return (
    <div role="dialog" aria-modal="true" aria-label="Your turn, one at a time" className="fixed inset-0 z-50 flex flex-col bg-bg">
      <div className="mx-auto flex w-full max-w-2xl min-h-0 flex-1 flex-col">
        <header className="flex items-center gap-3 px-4 pt-4 pb-2">
          <span className="text-[20px] font-semibold">Your turn</span>
          {current && (
            <span className="text-muted">
              {Math.min(at + 1, ids.length)} of {ids.length}
            </span>
          )}
          <span className="flex-1" />
          <span className="flex gap-1" aria-hidden="true">
            {ids.map((id, i) => (
              <span key={id} className={clsx("size-[7px] rounded-full", i < at ? "bg-[#6b6257]" : i === at ? "bg-waiting" : "bg-line-strong")} />
            ))}
          </span>
          <button type="button" aria-label="Close" onClick={onClose} className="-mr-1 flex size-10 items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg">
            <X size={18} aria-hidden="true" />
          </button>
        </header>
        {current ? (
          <>
            <FocusCard key={current.task.id} placed={current} board={board} projectId={projectId} />
            <div className="flex flex-col gap-2 px-4 pt-3 pb-[max(1rem,env(safe-area-inset-bottom))]">
              <div className="flex gap-2">
                {current.turn?.kind === "button" && current.turn.buttons.length > 0 ? (
                  current.turn.buttons.map((b, i, all) => (
                    <button
                      key={b.id}
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        press(current.task, b);

                        // A dialog asks first; else the task is done with here.
                        if (!b.input && b.steps.length === 0) later();
                      }}
                      className={clsx(
                        "min-h-12 flex-1 rounded-xl px-3 text-[15px] font-medium",
                        i === all.length - 1 ? "bg-accent text-[#1a0f06]" : "border border-line-strong text-fg",
                      )}
                    >
                      {b.label}
                    </button>
                  ))
                ) : (
                  <Link
                    to="/p/$projectId/tasks/$taskId"
                    params={{ projectId, taskId: current.task.id }}
                    className="flex min-h-12 flex-1 items-center justify-center rounded-xl bg-accent px-3 text-[15px] font-medium text-[#1a0f06]"
                  >
                    {current.turn?.kind === "question" ? "Answer" : "Open the task"}
                  </Link>
                )}
              </div>
              <button type="button" onClick={later} className="min-h-11 rounded-xl text-[14px] text-muted hover:text-fg">
                Later
              </button>
            </div>
          </>
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
            <span className="text-[20px] font-semibold">{left > 0 ? "You went through all of them" : "Nothing waits for you"}</span>
            <span className="text-muted">
              {left > 0 && `${left} put off for later ${left === 1 ? "still waits" : "still wait"} for you. `}
              {working === 0 ? "No agent is at work." : `${working} ${working === 1 ? "agent is" : "agents are"} working.`} You get a notification when one needs you.
            </span>
            <div className="mt-2 flex gap-2">
              {ids.length > 0 && (
                <button type="button" onClick={() => setAt(0)} className="min-h-10 rounded-lg border border-line-strong px-4 text-fg">
                  Start over
                </button>
              )}
              <button type="button" onClick={onClose} className="min-h-10 rounded-lg bg-accent px-4 font-medium text-[#1a0f06]">
                Back to the board
              </button>
            </div>
          </div>
        )}
      </div>
      {dialog}
    </div>
  );
}

function FocusCard({ placed: { task, turn, why }, board, projectId }: { placed: Placed; board: Board; projectId: string }) {
  const detail = useQuery(taskQuery(task.id)).data;
  const newest = detail?.documents.toSorted((a, b) => b.created_at - a.created_at)[0];
  const doc = useQuery({ ...taskDocumentQuery(task.id, newest?.name ?? ""), enabled: !!newest }).data;
  const where = whereOf(board, task);

  return (
    <article className="mx-4 my-1 flex min-h-0 flex-1 flex-col gap-3 rounded-2xl border border-[#4a3a1c] bg-surface p-4">
      <div className="flex flex-wrap gap-1.5 text-[12px]">
        <span className="rounded-full bg-[#ffffff0d] px-2.5 py-0.5 text-muted">{where.workflow}</span>
        <span className="rounded-full bg-[#ffc53d1a] px-2.5 py-0.5 text-waiting">{where.column}</span>
      </div>
      <div>
        <span className="font-mono text-[12px] text-subtle">
          #{task.number} · waits {timeAgo(task.state_entered_at)}
        </span>
        <h2 className="mt-1 text-[20px] leading-tight font-semibold [overflow-wrap:anywhere]">{task.title}</h2>
      </div>
      {why && <p className="text-[14px] font-medium text-[#ff8a80]">{why}</p>}
      {turn?.kind === "question" && <p className="text-[15px] text-fg-2">{turn.text}</p>}
      <div className="min-h-0 flex-1 overflow-auto text-[14px] text-fg-2">
        {doc ? (
          <>
            <p className="mb-1.5 text-[12px] tracking-[0.04em] text-subtle uppercase">{doc.name}</p>
            <Markdown>{doc.content}</Markdown>
          </>
        ) : (
          task.description && <Markdown>{task.description}</Markdown>
        )}
      </div>
      {/* Without buttons, opening the task is the big button below already. */}
      {turn?.kind === "button" && turn.buttons.length > 0 && (
        <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: task.id }} className="text-[13px] text-[#ff9a5f]">
          Open the task →
        </Link>
      )}
    </article>
  );
}
