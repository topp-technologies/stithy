import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { api, type PluginView } from "../api";
import { onServerEvent } from "../live";
import { num, type Raw } from "../parse";

/** What a view's `badge` call answers (none: 0), asked again when the plugin says its views changed; `at`: in a workflow's editor, the workflow's id (its args' `workflow`). */
export function usePluginBadge(view: PluginView, projectId: string, taskId?: string, at?: string): number {
  const qc = useQueryClient();
  const name = view.view.badge;
  const key = ["plugins", view.plugin, "badge", projectId, view.view.id, taskId ?? null, at ?? null];

  const count = useQuery({
    queryKey: key,
    // What the plugin answers isn't Stithy's to trust: only a number counts.
    queryFn: () => api<Raw>(`/plugins/${encodeURIComponent(view.plugin)}/call`, { method: "POST", body: { project: projectId, task: taskId, view: view.view.id, name, args: at ? { workflow: at } : null } }),
    enabled: !!name,
    retry: false,
    select: (answer) => num(answer) ?? 0,
  }).data;

  useEffect(
    () =>
      onServerEvent((event) => {
        if (event.type === "plugin_changed" && event.plugin === view.plugin && (!event.project_id || event.project_id === projectId)) void qc.invalidateQueries({ queryKey: ["plugins", view.plugin, "badge", projectId] });
      }),
    [qc, view.plugin, projectId],
  );

  return count ?? 0;
}

/** The count a plugin's page or task tab shows beside its name (its `badge` call). */
export function PluginBadge({ view, projectId, taskId }: { view: PluginView; projectId: string; taskId?: string }) {
  const count = usePluginBadge(view, projectId, taskId);

  if (count <= 0) return null;

  return (
    <span title={`${count}`} className="rounded-full bg-surface-2 px-1.5 font-mono text-[11px] leading-[18px] text-muted">
      {count}
    </span>
  );
}
