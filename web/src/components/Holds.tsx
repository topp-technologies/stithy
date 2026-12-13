import { useState } from "react";
import { queryOptions, useQuery } from "@tanstack/react-query";
import { PauseCircle } from "lucide-react";

import { api, type Task } from "../api";
import type { TaskHold } from "../gen/TaskHold";
import { usePluginViews } from "../views";
import { Dialog } from "./Dialog";
import { PluginAbout } from "./PluginAbout";
import { PluginFrame } from "./PluginFrame";
import { Button } from "./ui";

// What pauses a task's agents: holds that plugins set (Budgets, at a
// limit). The core says why, and opens the plugin's view that does
// something about it ("Allow more"); the agents go on by themselves once
// nothing holds them.

// Live updates refresh ["holds"] when a hold is set or cleared.
export const taskHoldsQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["holds", taskId],
    queryFn: () => api<TaskHold[]>(`/tasks/${taskId}/holds`),
  });

/** Above the task, where it is seen on every screen (a phone's details are a tab of their own). */
export function TaskHoldsBanner({ task }: { task: Task }) {
  const holds = useQuery(taskHoldsQuery(task.id)).data ?? [];
  const dialogs = usePluginViews(task.project_id, "dialog");
  const [open, setOpen] = useState<TaskHold | null>(null);
  const shown = open?.action ? dialogs.find((v) => v.plugin === open.plugin && v.view.id === open.action?.view) : undefined;

  if (holds.length === 0) return null;

  return (
    <>
      {holds.map((h) => {
        const can = h.action && dialogs.some((v) => v.plugin === h.plugin && v.view.id === h.action?.view);

        return (
          <div key={`${h.plugin}:${h.reason}`} role="alert" className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-waiting-soft px-3 py-2 text-[13px] text-[#f5d59a] sm:px-5">
            <p className="flex min-w-0 flex-1 basis-64 items-start gap-1.5">
              <PauseCircle size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
              <span>
                Paused: {h.reason} Its agents go on by themselves once nothing holds them.
              </span>
            </p>
            {can && h.action && (
              <Button variant="primary" onClick={() => setOpen(h)} className="!min-h-8 max-sm:!min-h-11">
                {h.action.label}
              </Button>
            )}
          </div>
        );
      })}
      {open && shown && (
        <Dialog open onClose={() => setOpen(null)} title={open.action?.label ?? shown.view.name} headerActions={<PluginAbout view={shown} />} wide>
          <PluginFrame view={shown} projectId={task.project_id} taskId={task.id} at={task.id} fit onClose={() => setOpen(null)} />
        </Dialog>
      )}
    </>
  );
}
