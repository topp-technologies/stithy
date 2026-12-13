import { Link } from "@tanstack/react-router";
import clsx from "clsx";

import type { RelatedTask } from "../api";
import { TitleText } from "./ui";

/** The tasks split off this one: each a task of its own, with where it is. */
export function SubTasks({ projectId, tasks }: { projectId: string; tasks: RelatedTask[] }) {
  if (tasks.length === 0) return null;
  const done = tasks.filter((t) => t.done).length;

  return (
    <section aria-labelledby="sub-tasks-heading" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-baseline gap-x-3">
        <h2 id="sub-tasks-heading" className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">
          SUB-TASKS
        </h2>
        <span className="text-[12px] text-muted">
          {done} of {tasks.length} done
        </span>
      </div>
      <ol className="flex flex-col overflow-hidden rounded-xl border border-line" aria-label="Sub-tasks">
        {tasks.map((t) => (
          <li key={t.id} className="border-b border-line last:border-b-0">
            <Link
              to="/p/$projectId/tasks/$taskId"
              params={{ projectId, taskId: t.id }}
              className="flex min-h-11 items-center gap-3 px-3 py-2 hover:bg-surface-2"
            >
              <span className="font-mono text-[12px] text-subtle">#{t.number}</span>
              <span className={clsx("min-w-0 flex-1 truncate", t.done && "text-muted")}>
                <TitleText text={t.title} />
              </span>
              <span
                className={clsx(
                  "shrink-0 rounded-full border px-1.5 font-mono text-[10.5px]",
                  t.done ? "border-[#1f4a33] text-done" : "border-line text-muted",
                )}
              >
                {t.column}
              </span>
            </Link>
          </li>
        ))}
      </ol>
    </section>
  );
}

/** On a sub-task: the task it was split off. */
export function PartOf({ projectId, parent }: { projectId: string; parent: RelatedTask | null }) {
  if (!parent) return null;

  return (
    <p className="text-[13px] text-muted">
      Part of{" "}
      <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: parent.id }} className="text-accent hover:underline">
        #{parent.number} {parent.title}
      </Link>
    </p>
  );
}
