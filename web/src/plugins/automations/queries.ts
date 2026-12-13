// Automations' requests: to its plugin (the frame's transport sends the
// paths under …/automations there) and to Stithy as the person looking.

import { queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "../../api";
import type { Automation, AutomationProposal, AutomationRun, AutomationSaved, OptionField, SaveAutomation } from "./types";

/** Whether a path is the plugin's to answer. */
export const ownPath = (path: string) => /^\/projects\/[^/]+\/automations(\/|\?|$)/.test(path) || path.startsWith("/automations/") || path.startsWith("/automation-runs/");

export const automationsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["automations", projectId],
    queryFn: () => api<Automation[]>(`/projects/${projectId}/automations`),
  });

export const runsQuery = (projectId: string, id: string) =>
  queryOptions({
    // Under ["automations", projectId], which the plugin's changes refresh.
    queryKey: ["automations", projectId, "runs", id],
    queryFn: () => api<AutomationRun[]>(`/automations/${id}/runs`),
  });

/** What the assistant proposed, waiting to be opened. */
export const proposalQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["automations", projectId, "proposal"],
    queryFn: () => api<AutomationProposal | null>(`/projects/${projectId}/automations/proposal`),
  });

/** The options other plugins add to the editor. */
export const fieldsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["automations", projectId, "fields"],
    queryFn: () => api<OptionField[]>(`/projects/${projectId}/automations/fields`),
    staleTime: 60_000,
  });

export function useSave(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, body }: { id?: string; body: SaveAutomation }) =>
      id ? api<AutomationSaved>(`/automations/${id}`, { method: "PUT", body }) : api<AutomationSaved>(`/projects/${projectId}/automations`, { method: "POST", body }),
    onSettled: () => void qc.invalidateQueries({ queryKey: ["automations", projectId] }),
  });
}
