// Knowledge's requests: to its plugin (the frame's transport sends the
// paths under …/knowledge there) and to Stithy as the person looking.

import { keepPreviousData, queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "../../api";
import type { BranchCheck, Knowledge, KnowledgeInput, KnowledgeList, KnowledgeSettings, McpTools, NewDispute, Review, Seen, SettleDispute, SourceChange } from "./types";

/** Whether a path is the plugin's to answer. */
export const ownPath = (path: string) => /^\/projects\/[^/]+\/knowledge(\/|\?|$)/.test(path) || /^\/tasks\/[^/]+\/knowledge\//.test(path);

/** What a list of the project's knowledge shows: words, states (comma-separated), a category, a tag, a task's, only those out of date. */
export interface KnowledgeFilter {
  q?: string;
  state?: string;
  category?: string;
  tag?: string;
  task?: string;
  stale?: "true";
  disputed?: "true";
  topic?: string;
  label?: string;
  /** Another plugin's filter (`<plugin>/<id>`). */
  only?: string;
}

export const knowledgeQuery = (projectId: string, filter: KnowledgeFilter = {}) =>
  queryOptions({
    queryKey: ["knowledge", projectId, filter],
    queryFn: () => {
      const params = new URLSearchParams(Object.entries(filter).filter((e): e is [string, string] => !!e[1]));

      return api<KnowledgeList>(`/projects/${projectId}/knowledge?${params}`);
    },
    // What other plugins add to each entry goes with it.
    select: (list) => ({ ...list, entries: list.entries.map((k) => ({ ...k, panels: list.panels[k.id] ?? [] })) }),
    placeholderData: keepPreviousData,
  });

function useKnowledgeChange<V, R>(projectId: string, change: (v: V) => Promise<R>) {
  const qc = useQueryClient();

  return useMutation({ mutationFn: change, onSuccess: () => qc.invalidateQueries({ queryKey: ["knowledge", projectId] }) });
}

export const useAddKnowledge = (projectId: string) => useKnowledgeChange(projectId, (input: KnowledgeInput) => api<Knowledge>(`/projects/${projectId}/knowledge`, { method: "POST", body: input }));

export const useEditKnowledge = (projectId: string) =>
  useKnowledgeChange(projectId, ({ id, input }: { id: string; input: KnowledgeInput }) => api<Knowledge>(`/projects/${projectId}/knowledge/${id}`, { method: "PUT", body: input }));

export const useDeleteKnowledge = (projectId: string) => useKnowledgeChange(projectId, (id: string) => api(`/projects/${projectId}/knowledge/${id}`, { method: "DELETE" }));

/** Accepts or rejects proposals, one or several. */
export const useReviewKnowledge = (projectId: string) => useKnowledgeChange(projectId, (review: Review) => api<Knowledge[]>(`/projects/${projectId}/knowledge/review`, { method: "POST", body: review }));

/** Says an entry is wrong: another entry (its number) says otherwise, or the reason does. */
export const useDisputeKnowledge = (projectId: string) =>
  useKnowledgeChange(projectId, ({ id, dispute }: { id: string; dispute: NewDispute }) => api(`/projects/${projectId}/knowledge/${id}/disputes`, { method: "POST", body: dispute }));

/** Settles a dispute: which entry holds, both (with a note), or neither. */
export const useSettleDispute = (projectId: string) =>
  useKnowledgeChange(projectId, ({ id, settle }: { id: string; settle: SettleDispute }) => api(`/projects/${projectId}/knowledge/disputes/${id}/settle`, { method: "POST", body: settle }));

/** The MCP tools the project's knowledge cites, and the servers of its .mcp.json. */
export const mcpToolsQuery = (projectId: string) => queryOptions({ queryKey: ["knowledge", projectId, "mcp-tools"], queryFn: () => api<McpTools>(`/projects/${projectId}/knowledge/mcp-tools`) });

/** What the task's working copy changed about the entries' cited code. */
export const branchCheckQuery = (projectId: string, taskId: string) =>
  queryOptions({ queryKey: ["knowledge", projectId, "branch", taskId], queryFn: () => api<BranchCheck>(`/tasks/${taskId}/knowledge/branch`) });

/** What a task's agents read: pages, files, MCP calls with the page they lead to. */
export const seenQuery = (projectId: string, taskId: string) => queryOptions({ queryKey: ["knowledge", projectId, "seen", taskId], queryFn: () => api<Seen[]>(`/tasks/${taskId}/knowledge/seen`) });

/** Checks an entry's sources now. */
export const useCheckKnowledge = (projectId: string) => useKnowledgeChange(projectId, (id: string) => api<Knowledge>(`/projects/${projectId}/knowledge/${id}/check`, { method: "POST" }));

/** The entry still holds: its sources are taken as they are now. */
export const useConfirmKnowledge = (projectId: string) => useKnowledgeChange(projectId, (id: string) => api<Knowledge>(`/projects/${projectId}/knowledge/${id}/confirm`, { method: "POST" }));

/** What changed in an entry's source since it was written (as of the check at `checkedAt`). */
export const sourceChangeQuery = (projectId: string, id: string, position: number, checkedAt: number | undefined) =>
  queryOptions({
    queryKey: ["knowledge", projectId, "change", id, position, checkedAt],
    queryFn: () => api<SourceChange>(`/projects/${projectId}/knowledge/${id}/sources/${position}/change`),
    staleTime: Infinity,
  });

export const useKnowledgeSettings = (projectId: string) =>
  useKnowledgeChange(projectId, (settings: KnowledgeSettings) => api<KnowledgeSettings>(`/projects/${projectId}/knowledge/settings`, { method: "PUT", body: settings }));
