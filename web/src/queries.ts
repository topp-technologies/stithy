import { queryOptions, useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { setFlowKinds } from "./flowKinds";
import { setHarnessCatalog } from "./harnessCatalog";

import {
  api,
  installPlugin,
  type AcpAgent,
  type AcpAgentInput,
  type Permissions,
  type PluginInfo,
  type ApiScope,
  type Delegation,
  type PluginAccess,
  type PluginLogLine,
  type ActiveAgent,
  type TaskTerminal,
  type TaskTerminalView,
  type Person,
  type Moment,
  type Story,
  type TaskOutput,
  type AddBlock,
  type RemoveStates,
  type ApplyProposal,
  type LabelRemoved,
  type RemoveLabel,
  type SetSkip,
  type BlockInfo,
  type BlockResult,
  type Composition,
  type AssistantSettings,
  type AssistantView,
  type StartAssistant,
  type TaskAssistantMessage,
  type NotificationSettings,
  type SaveNotifications,
  type TestEmail,
  type TaskAssistantView,
  type RoundView,
  type TaskUsage,
  type CommentAction,
  type PrComment,
  type PullRequestCheck,
  type LibraryInput,
  type LibraryItemView,
  type AgentOverride,
  type AgentSession,
  type Chat,
  type ModelInfo,
  type ProjectOverview,
  type WorktreeChoice,
  type Board,
  type ProjectWorkflow,
  type PageSiteInput,
  type PageSiteSaved,
  type PageSites,
  type Label,
  type ModelLocations,
  type Task,
  type TaskDetail,
  type TaskDocument,
  type TaskFile,
  type Workflow,
  type DirListing,
  type HarnessId,
  type HarnessDescriptor,
  type KindInfo,
  type HarnessListing,
  type Project,
  type ProjectView,
  type SessionDetail,
  type SessionList,
  type SystemInfo,
  type Worktree,
  type WorktreeView,
  type Changes,
  type DiffSide,
  type DirEntry,
  type FileChange,
  type FileContent,
  type FileDiff,
  type KeptDiff,
  type ReviewComment,
  type ReviewScope,
  type Profile,
  type ProfileSpec,
  type ImportSource,
  type ImportSourceInput,
  type ImportSources,
  type ImportWebhook,
  type ImportPerson,
  type SettleUpstream,
  type Upstream,
  type LinkKind,
  type TrackerFailing,
  type AgentToolGroup,
  type PluginView,
  type Marketplace,
  type InstallRequest,
  type RemovalReport,
  type AddRequest,
  type Added,
  type CollectionView,
  type NewPluginCollection,
  type MadePlugin,
  type NewCollectionPlugin,
  type StartPluginSession,
  type ReleasePlugin,
  type AddForPeople,
  type PluginReleased,
} from "./api";

export const projectsQuery = queryOptions({
  queryKey: ["projects"],
  queryFn: () => api<ProjectView[]>("/projects"),
});

/** Task counts, worktrees and recent activity of every project. */
export const overviewQuery = queryOptions({
  queryKey: ["projects", "overview"],
  queryFn: () => api<ProjectOverview>("/projects/overview"),
});

/** Every file of a worktree, for the file finder. */
export const pathsQuery = (projectId: string, worktreeId: string) =>
  queryOptions({
    queryKey: ["paths", projectId, worktreeId],
    queryFn: () => api<{ paths: string[]; truncated: boolean }>(`/projects/${projectId}/worktrees/${worktreeId}/paths`),
    staleTime: 30_000,
  });

export const worktreesQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["worktrees", projectId],
    queryFn: () => api<WorktreeView[]>(`/projects/${projectId}/worktrees`),
    // Git status changes outside our events (agents editing files).
    refetchInterval: 15_000,
  });

export const sessionsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["sessions", projectId],
    queryFn: () => api<SessionList>(`/projects/${projectId}/sessions`),
  });

export const sessionQuery = (sessionId: string) =>
  queryOptions({
    queryKey: ["session", sessionId],
    queryFn: () => api<SessionDetail>(`/sessions/${sessionId}`),
  });

export const systemQuery = queryOptions({
  queryKey: ["system"],
  queryFn: () => api<SystemInfo>("/system"),
  staleTime: 5 * 60_000,
});

/** What the server's harnesses are; loaded before the app shows a page (see `harness.ts`). */
export const flowKindsQuery = queryOptions({
  queryKey: ["flow-kinds"],
  queryFn: async () => {
    const list = await api<KindInfo[]>("/flow-kinds");

    setFlowKinds(list);

    return list;
  },
  staleTime: Infinity,
});

export const harnessCatalogQuery = queryOptions({
  queryKey: ["harness-catalog"],
  queryFn: async () => {
    const list = await api<HarnessDescriptor[]>("/harness-catalog");

    setHarnessCatalog(list);

    return list;
  },
  staleTime: Infinity,
});

/** The server's harnesses as installed for the user's account (looking may run them). */
export const harnessesQuery = queryOptions({
  queryKey: ["harnesses"],
  queryFn: () => api<HarnessListing[]>("/harnesses"),
  staleTime: 5 * 60_000,
});

export const modelsQuery = (harness: HarnessId) =>
  queryOptions({
    queryKey: ["models", harness],
    queryFn: () => api<ModelInfo[]>(`/harnesses/${harness}/models`),
    staleTime: 10 * 60_000,
  });

/** Running sessions in all projects; kept current by live events. */
export const agentsQuery = queryOptions({
  queryKey: ["agents"],
  queryFn: () => api<ActiveAgent[]>("/agents"),
});

/** A session's conversation, or one of its sub-agents'. */
export const chatQuery = (sessionId: string, agent?: string, live = false) =>
  queryOptions({
    queryKey: ["chat", sessionId, agent ?? null],
    queryFn: () => api<Chat>(`/sessions/${sessionId}/chat${agent ? `?agent=${encodeURIComponent(agent)}` : ""}`),
    // Transcripts change without events of their own while the agent works.
    refetchInterval: live ? 2_000 : false,
  });

export const prefQuery = <T,>(name: string) =>
  queryOptions({
    queryKey: ["pref", name],
    queryFn: () => api<T | null>(`/prefs/${name}`),
    staleTime: Infinity,
  });

/**
 * Shows a preference's new value before its write is through. At once, not
 * after waiting for the cancelling below: a ticked box would be unticked
 * again for that long. A load
 * still in flight would bring the old value back, so it is cancelled, which
 * puts the value from before the load back; hence the second time.
 */
async function prefShown<T>(qc: QueryClient, name: string, value: T) {
  const queryKey = ["pref", name];
  const cancelled = qc.cancelQueries({ queryKey });

  qc.setQueryData(queryKey, value);
  await cancelled;
  qc.setQueryData(queryKey, value);
}

/**
 * After a write of a preference: a load that ran next to the write may hold
 * the value from before it, so it is dropped and, once no write is left,
 * the preference is loaded again.
 */
async function prefWritten<T>(qc: QueryClient, name: string, merged?: T | null) {
  const queryKey = ["pref", name];

  await qc.cancelQueries({ queryKey });

  prefChannel?.postMessage(name);

  // This write still counts as running here. A later one shows its own value already.
  if (qc.isMutating({ mutationKey: queryKey }) > 1) return;

  if (merged !== undefined) qc.setQueryData(queryKey, merged);

  void qc.invalidateQueries({ queryKey });
}

export function useSetPref<T>(name: string) {
  const qc = useQueryClient();

  const mutation = useMutation({
    mutationKey: ["pref", name],
    mutationFn: (value: T) => api(`/prefs/${name}`, { method: "PUT", body: value }),
    onMutate: (value) => prefShown(qc, name, value),
    onSuccess: () => prefWritten(qc, name),
  });

  // The new value shows in the same render as the click: onMutate runs a moment later, and a
  // checkbox bound to the preference was ticked back in between.
  const mutate = (value: T, options?: Parameters<typeof mutation.mutate>[1]) => {
    qc.setQueryData(["pref", name], value);
    mutation.mutate(value, options);
  };

  return { ...mutation, mutate };
}

/**
 * What changed between two versions of an object preference, as the server
 * merges it: fields set, and items added to or taken from its list fields.
 */
export interface PrefPatch<T> {
  set: Partial<T>;
  add: Partial<T>;
  remove: Partial<T>;
}

/** Tells this browser's other tabs that a preference changed. */
const prefChannel = typeof BroadcastChannel === "undefined" ? null : new BroadcastChannel("stithy-prefs");

/** Reloads a preference when another tab changed it. */
export function usePrefSync(name: string) {
  const qc = useQueryClient();

  useEffect(() => {
    if (!prefChannel) return;

    const heard = (e: MessageEvent) => {
      if (e.data !== name) return;

      // A write of this tab is on its way: a load now could come back with the value from
      // before it and undo what is shown. The write loads the preference again when done.
      if (qc.isMutating({ mutationKey: ["pref", name] })) return;

      void qc.invalidateQueries({ queryKey: ["pref", name] });
    };

    prefChannel.addEventListener("message", heard);

    return () => prefChannel.removeEventListener("message", heard);
  }, [qc, name]);
}

/**
 * Changes part of an object preference: the server merges it into what it
 * has, so two tabs keep each other's changes. Returns the whole value.
 */
export function usePatchPref<T>(name: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationKey: ["pref", name],
    mutationFn: ({ patch }: { patch: PrefPatch<T>; shown: T }) => api<T | null>(`/prefs/${name}`, { method: "PATCH", body: patch }),
    // Shown at once; the merged value replaces it.
    onMutate: ({ shown }) => prefShown(qc, name, shown),
    onSuccess: (merged) => prefWritten(qc, name, merged),
  });
}

// --- profiles ---

export const profilesQuery = queryOptions({
  queryKey: ["profiles"],
  queryFn: () => api<Profile[]>("/profiles"),
});


export function useSaveProfile() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, ...spec }: ProfileSpec & { id?: string }) =>
      id ? api<Profile>(`/profiles/${id}`, { method: "PUT", body: spec }) : api<Profile>("/profiles", { method: "POST", body: spec }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["profiles"] }),
  });
}

export function useDeleteProfile() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/profiles/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["profiles"] }),
  });
}

/** The agents of every project, plus the project's own when given. */
export const libraryQuery = (projectId?: string) =>
  queryOptions({
    queryKey: ["library", projectId ?? "global"],
    queryFn: () => api<LibraryItemView[]>(`/library${projectId ? `?project=${projectId}` : ""}`),
  });

export function useSaveLibraryItem() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, ...input }: LibraryInput & { id?: string }) =>
      id
        ? api<unknown>(`/library/${id}`, { method: "PUT", body: input })
        : api<unknown>("/library", { method: "POST", body: input }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["library"] }),
  });
}

export function useDeleteLibraryItem() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/library/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["library"] }),
  });
}

export const dirsQuery = (path: string | null) =>
  queryOptions({
    queryKey: ["dirs", path],
    queryFn: () => api<DirListing>(`/fs/dirs${path ? `?path=${encodeURIComponent(path)}` : ""}`),
  });

export function useAddProject() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (path: string) => api<Project>("/projects", { method: "POST", body: { path } }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["projects"] }),
  });
}

export function useRemoveProject() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/projects/${id}`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["projects"] });
      // The tutorial's example project ends the tutorial with it.
      void qc.invalidateQueries({ queryKey: ["pref", "tutorial"] });
    },
  });
}

export function useCreateWorktree(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: { name: string; branch?: string; base?: string }) =>
      api<Worktree>(`/projects/${projectId}/worktrees`, { method: "POST", body }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["worktrees", projectId] }),
  });
}

export function useRemoveWorktree(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, force, deleteBranch }: { id: string; force?: boolean; deleteBranch?: boolean }) =>
      api(`/projects/${projectId}/worktrees/${id}?force=${!!force}&delete_branch=${!!deleteBranch}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["worktrees", projectId] }),
  });
}

export function useSyncWorktrees(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: () => api<WorktreeView[]>(`/projects/${projectId}/worktrees/sync`, { method: "POST" }),
    onSuccess: (data) => qc.setQueryData(worktreesQuery(projectId).queryKey, data),
  });
}

/** Keeps the list and detail caches in step with a fresh session object. */
export function storeSession(qc: ReturnType<typeof useQueryClient>, session: AgentSession) {
  // A load still on its way may carry an older state than this update: drop
  // it and load again. (Invalidating alone would reuse a first load in flight.)
  for (const queryKey of [sessionsQuery(session.project_id).queryKey, sessionQuery(session.id).queryKey]) {
    if (qc.isFetching({ queryKey, exact: true })) {
      void qc.cancelQueries({ queryKey, exact: true }).then(() => qc.invalidateQueries({ queryKey, exact: true }));
    }
  }

  qc.setQueryData(sessionsQuery(session.project_id).queryKey, (old) => {
    if (!old) return old;
    const exists = old.sessions.some((s) => s.id === session.id);

    return {
      ...old,
      sessions: exists
        ? old.sessions.map((s) => (s.id === session.id ? session : s))
        : [session, ...old.sessions],
    };
  });
  qc.setQueryData(sessionQuery(session.id).queryKey, (old) => (old ? { ...old, ...session } : old));
}

function useSessionAction<TVars>(request: (vars: TVars) => Promise<AgentSession>) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: request,
    onSuccess: (session) => storeSession(qc, session),
  });
}

export function useStartSession(projectId: string) {
  return useSessionAction(
    (body: {
      worktree_id: string;
      harness: HarnessId;
      prompt?: string;
      model?: string;
      title?: string;
      profile_id?: string;
      permission_mode?: string;
      attachments?: string[];
      agent?: string;
      runner?: string;
      terminal?: boolean;
    }) =>
      api<AgentSession>(`/projects/${projectId}/sessions`, { method: "POST", body }),
  );
}

export const useStopSession = () =>
  useSessionAction((id: string) => api<AgentSession>(`/sessions/${id}/stop`, { method: "POST" }));

export const useResumeSession = () =>
  useSessionAction((id: string) => api<AgentSession>(`/sessions/${id}/resume`, { method: "POST" }));

export const useForkSession = () =>
  useSessionAction(({ id, ...body }: { id: string; prompt?: string; worktree_id?: string }) =>
    api<AgentSession>(`/sessions/${id}/fork`, { method: "POST", body }),
  );

export function useDeleteSession(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/sessions/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["sessions", projectId] }),
  });
}

export function useSendPrompt() {
  return useMutation({
    mutationFn: ({ id, text, submit = true, attachments }: { id: string; text: string; submit?: boolean; attachments?: string[] }) =>
      api(`/sessions/${id}/prompt`, { method: "POST", body: { text, submit, attachments }, keepalive: true }),
  });
}

/** The agent a usage limit stopped waits for you rather than continuing at the reset. */
export function useCancelResume() {
  return useMutation({
    mutationFn: (id: string) => api<AgentSession>(`/sessions/${id}/resume_at`, { method: "DELETE" }),
  });
}

/** Switches a running Claude agent's permission mode. */
export function useSetMode() {
  return useMutation({
    mutationFn: ({ id, mode }: { id: string; mode: string }) =>
      api<AgentSession>(`/sessions/${id}/mode`, { method: "POST", body: { mode } }),
  });
}

/** Answers the permission prompt a Claude agent waits on. */
export function useAnswerPermission() {
  const qc = useQueryClient();

  return useMutation({
    // `option`: one of the options a session without a terminal's agent offered.
    mutationFn: ({ id, allow, option }: { id: string; allow: boolean; option?: string }) =>
      api(`/sessions/${id}/permission`, { method: "POST", body: { allow, option } }),
    onSuccess: (_, { id }) => qc.invalidateQueries({ queryKey: ["chat", id] }),
  });
}

/** Answers what a chat's agent asks with its own question tool, one answer per question; none turns them down. */
export function useAnswerChatQuestions(sessionId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (answer: { answers: { options: number[]; text?: string }[] }) => api(`/sessions/${sessionId}/answer`, { method: "POST", body: answer }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["chat", sessionId] }),
  });
}

/** Stops what a session without a terminal is doing; the agent stays. */
export function useInterruptSession() {
  return useMutation({
    mutationFn: (id: string) => api(`/sessions/${id}/cancel`, { method: "POST" }),
  });
}

// --- tasks & workflows ---

/** The project's board: all its tasks and workflows (`workflow` is the default one's). */
export const boardQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["board", projectId],
    queryFn: () => api<Board>(`/projects/${projectId}/board`),
  });

export const taskQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["task", taskId],
    queryFn: () => api<TaskDetail>(`/tasks/${taskId}`),
  });

/** A task's review rounds, oldest first, with their line comments. */
export const roundsQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["rounds", taskId],
    queryFn: () => api<RoundView[]>(`/tasks/${taskId}/rounds`),
  });

/** The tokens a task's sessions used, in all, per place and per session. */
export const taskUsageQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["usage", taskId],
    queryFn: () => api<TaskUsage>(`/tasks/${taskId}/usage`),
  });

export const prCommentsQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["pr-comments", taskId],
    queryFn: () => api<PrComment[]>(`/tasks/${taskId}/pr-comments`),
  });

/** What the user decides about a pull request comment; the reply always goes along. */
export function useDecidePrComment(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, ...decision }: { id: string; action: CommentAction | null; reply: string }) =>
      api<PrComment>(`/tasks/${taskId}/pr-comments/${id}`, { method: "PATCH", body: decision }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["pr-comments", taskId] }),
  });
}

/** Looks at the task's pull request now. */
export function useCheckPullRequest(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: () => api<PullRequestCheck>(`/tasks/${taskId}/pull-request/check`, { method: "POST" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["pr-comments", taskId] });
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
    },
  });
}

/** Brings an imported task up to date with its issue now, whatever the source's filter. */
export function useSyncTicket(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: () => api(`/tasks/${taskId}/ticket/sync`, { method: "POST" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
      void qc.invalidateQueries({ queryKey: ["board"] });
    },
  });
}

/** Everything that happened to a task, oldest first. */
export const taskStoryQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["story", taskId],
    queryFn: () => api<Story>(`/tasks/${taskId}/story`),
  });

/** The task as it was at `at`: the code then and its line comments. Past moments don't change. */
export const momentQuery = (taskId: string, at: number) =>
  queryOptions({
    queryKey: ["moment", taskId, at],
    queryFn: () => api<Moment>(`/tasks/${taskId}/moment?at=${at}`),
  });

/** One file's diff in a snapshot of a task's worktree. */
export const snapshotDiffQuery = (taskId: string, snapshotId: string, file: FileChange, since = false) =>
  queryOptions({
    queryKey: [since ? "since-diff" : "snapshot-diff", snapshotId, file.path, file.old_path],
    queryFn: () => {
      const q = new URLSearchParams({ path: file.path });

      if (file.old_path) q.set("old_path", file.old_path);

      if (since) q.set("since", "true");

      return api<FileDiff>(`/tasks/${taskId}/snapshots/${snapshotId}/diff?${q}`);
    },
    // Then stays as it was; since then changes with the worktree.
    staleTime: since ? 0 : Infinity,
  });

/** What changed in the task's worktree since a snapshot. */
export const changesSinceQuery = (taskId: string, snapshotId: string) =>
  queryOptions({
    queryKey: ["since", snapshotId],
    queryFn: () => api<FileChange[]>(`/tasks/${taskId}/snapshots/${snapshotId}/since`),
  });

/** Deletes one version of an output. */
export function useDeleteOutput(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (outputId: string) => api(`/tasks/${taskId}/outputs/${outputId}`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["outputs", taskId] });
      void qc.invalidateQueries({ queryKey: ["story", taskId] });
    },
  });
}

/** Every version of the agents' outputs on a task, oldest first. */
export const taskOutputsQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["outputs", taskId],
    queryFn: () => api<TaskOutput[]>(`/tasks/${taskId}/outputs`),
  });

/** Where an output's content is: pictures and logs show from it, files download. */
export const outputUrl = (taskId: string, outputId: string) => `/api/tasks/${taskId}/outputs/${outputId}`;

/** A log's text. Versions don't change. */
export const outputTextQuery = (taskId: string, outputId: string) =>
  queryOptions({
    queryKey: ["output-text", outputId],
    queryFn: async () => {
      const res = await fetch(outputUrl(taskId, outputId), { credentials: "same-origin" });

      if (!res.ok) throw new Error(`Couldn't load the log (${res.status})`);

      return res.text();
    },
    staleTime: Infinity,
  });

/** Notes that the user looked at the task now. */
export const markTaskSeen = (taskId: string) => api<void>(`/tasks/${taskId}/seen`, { method: "POST" });

export const taskDocumentQuery = (taskId: string, name: string, version?: number) =>
  queryOptions({
    queryKey: ["task-document", taskId, name, version ?? "latest"],
    queryFn: () => api<TaskDocument>(`/tasks/${taskId}/documents/${name}${version ? `?version=${version}` : ""}`),
  });

export const blocksQuery = queryOptions({
  queryKey: ["workflow-blocks"],
  queryFn: () => api<BlockInfo[]>("/workflow-blocks"),
  staleTime: Infinity,
});

/** A workflow from blocks, not saved; for the tutorial's example project, run by the demo agent. */
export const composeQuery = (projectId: string, c: Composition) =>
  queryOptions({
    queryKey: ["workflow-compose", projectId, c],
    queryFn: () => api<Workflow>(`/workflow-compose?project=${projectId}`, { method: "POST", body: c }),
    staleTime: Infinity,
  });

/** The workflow with a block added (not saved), and what to check. */
export function useAddBlock() {
  return useMutation({
    mutationFn: (body: AddBlock) => api<BlockResult>("/workflow-add-block", { method: "POST", body }),
  });
}

/** The workflow without some columns, reconnected (not saved), and what changed. */
export function useRemoveStates() {
  return useMutation({
    mutationFn: (body: RemoveStates) => api<BlockResult>("/workflow-remove-states", { method: "POST", body }),
  });
}

/** Takes a label off every task of the project. */
export function useRemoveLabel(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (label: string) => api<LabelRemoved>(`/projects/${projectId}/labels/remove`, { method: "POST", body: { label } satisfies RemoveLabel }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

/** The workflow with a block's skip button set or taken away (not saved). */
export function useSetSkip() {
  return useMutation({
    mutationFn: (body: SetSkip) => api<BlockResult>("/workflow-skip", { method: "POST", body }),
  });
}

/** Writes a fresh task into the board and detail caches. */
export function storeTask(qc: ReturnType<typeof useQueryClient>, task: Task) {
  // Every board of the project holds all its tasks.
  qc.setQueriesData<Board>({ queryKey: ["board", task.project_id] }, (old) => {
    if (!old) return old;
    const exists = old.tasks.some((t) => t.id === task.id);

    return { ...old, tasks: exists ? old.tasks.map((t) => (t.id === task.id ? task : t)) : [...old.tasks, task] };
  });
  // The detail carries the buttons of the current state; refetch it.
  void qc.invalidateQueries({ queryKey: ["task", task.id] });
}

export function useCreateTask(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: {
      title: string;
      description: string;
      labels?: string[];
      worktree?: WorktreeChoice;
      workflow_id?: string;
      assignee_id?: string | null;
    }) =>
      api<Task>(`/projects/${projectId}/tasks`, { method: "POST", body }),
    onSuccess: (task) => storeTask(qc, task),
  });
}

export function useUpdateTask() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, ...body }: { id: string; title?: string; description?: string; labels?: string[] }) =>
      api<Task>(`/tasks/${id}`, { method: "PATCH", body }),
    onSuccess: (task) => storeTask(qc, task),
  });
}

/** Who the project's tasks can be assigned to; one person (Community) means no assigning. */
export const peopleQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["people", projectId],
    queryFn: () => api<Person[]>(`/projects/${projectId}/people`),
    staleTime: 60_000,
  });

/** Assigns a task to someone, or (null) to nobody. */
export function useAssignTask() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, userId }: { id: string; userId: string | null }) =>
      api<Task>(`/tasks/${id}/assignee`, { method: "PUT", body: { user_id: userId } }),
    onSuccess: (task) => {
      storeTask(qc, task);
      void qc.invalidateQueries({ queryKey: ["agents"] });
    },
  });
}

export function useSetTaskWorktree() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, choice }: { id: string; choice: WorktreeChoice }) =>
      api<Task>(`/tasks/${id}/worktree`, { method: "PUT", body: choice }),
    onSuccess: (task) => {
      storeTask(qc, task);
      void qc.invalidateQueries({ queryKey: ["worktrees", task.project_id] });
    },
  });
}

export function useMoveTask() {
  const qc = useQueryClient();

  return useMutation({
    // `past_gates`: a project owner's "Move anyway", past the gates that refused.
    mutationFn: ({ id, state, position, past_gates }: { id: string; state: string; position?: number; past_gates?: boolean }) =>
      api<Task>(`/tasks/${id}/move`, { method: "POST", body: { state, position, past_gates } }),
    onSuccess: (task) => storeTask(qc, task),
    onError: () => void qc.invalidateQueries({ queryKey: ["board"] }),
  });
}

export function usePressButton() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ taskId, button, input, agent, past_gates }: { taskId: string; button: string; input?: string; agent?: AgentOverride; past_gates?: boolean }) =>
      api<Task>(`/tasks/${taskId}/buttons/${button}`, { method: "POST", body: { input, agent, past_gates } }),
    onSuccess: (task) => storeTask(qc, task),
  });
}

export function useDeleteTask(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/tasks/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

export function useSaveDocument(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ name, content }: { name: string; content: string }) =>
      api<TaskDocument>(`/tasks/${taskId}/documents/${name}`, { method: "PUT", body: { content } }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
      void qc.invalidateQueries({ queryKey: ["task-document", taskId] });
    },
  });
}

export function useAddNote(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (text: string) => api(`/tasks/${taskId}/notes`, { method: "POST", body: { text } }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["story", taskId] }),
  });
}

/** The project's pages sites (Confluence's), whose pages plugins read (knowledge checks its sources there), and the trackers that read such sites. */
export const pageSitesQuery = (projectId: string) => queryOptions({ queryKey: ["page-sites", projectId], queryFn: () => api<PageSites>(`/projects/${projectId}/page-sites`) });

export function useAddPageSite(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (input: PageSiteInput) => api<PageSiteSaved>(`/projects/${projectId}/page-sites`, { method: "POST", body: input }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["page-sites", projectId] }),
  });
}

export function useDeletePageSite(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/projects/${projectId}/page-sites/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["page-sites", projectId] }),
  });
}

/** The ACP agents an admin added (Settings → Agents), each a harness. */
export const acpAgentsQuery = queryOptions({ queryKey: ["acp-agents"], queryFn: () => api<AcpAgent[]>("/acp-agents") });

/** Adds an ACP agent (`slug` null) or changes one; the harnesses follow. */
export function useSaveAcpAgent() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ slug, input }: { slug: string | null; input: AcpAgentInput }) =>
      slug ? api<AcpAgent>(`/acp-agents/${slug}`, { method: "PUT", body: input }) : api<AcpAgent>("/acp-agents", { method: "POST", body: input }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["acp-agents"] });
      pluginsChanged(qc);
    },
  });
}

export function useRemoveAcpAgent() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (slug: string) => api(`/acp-agents/${slug}`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["acp-agents"] });
      pluginsChanged(qc);
    },
  });
}

/** Where the server's models run (the daemon config's `[[model_locations]]`). */
export const modelLocationsQuery = queryOptions({ queryKey: ["model-locations"], queryFn: () => api<ModelLocations>("/model-locations") });

/** Answers what one of the task's agents asks: an option or own words; neither dismisses it. */
export function useAnswerQuestion(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (answer: { answers: { options: number[]; text?: string }[] }) => api<Task>(`/tasks/${taskId}/answer`, { method: "POST", body: answer }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
      void qc.invalidateQueries({ queryKey: ["story", taskId] });
      void qc.invalidateQueries({ queryKey: ["decisions"] });
    },
  });
}

export const taskFilesQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["task-files", taskId],
    queryFn: () => api<TaskFile[]>(`/tasks/${taskId}/files`),
  });

/** Moves uploads onto a task. */
export function useAddTaskFiles() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ taskId, uploads }: { taskId: string; uploads: string[] }) =>
      api<TaskFile[]>(`/tasks/${taskId}/files`, { method: "POST", body: { uploads } }),
    onSuccess: (_, { taskId }) => qc.invalidateQueries({ queryKey: ["task-files", taskId] }),
  });
}

export function useDeleteTaskFile(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (fileId: string) => api(`/tasks/${taskId}/files/${fileId}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["task-files", taskId] }),
  });
}

/** Which models may read one of the task's files. */
export function useLabelTaskFile(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ fileId, label }: { fileId: string; label: Label }) => api(`/tasks/${taskId}/files/${fileId}/label`, { method: "PUT", body: { label } }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["task-files", taskId] }),
  });
}

export function useStartTaskSession(taskId: string) {
  return useSessionAction(
    (body: {
      harness: HarnessId;
      prompt?: string;
      model?: string;
      worktree_id?: string;
      profile_id?: string;
      task_files?: boolean;
      permission_mode?: string;
      agent?: string;
    }) =>
      api<AgentSession>(`/tasks/${taskId}/sessions`, { method: "POST", body }),
  );
}

/** Saves one of the project's workflows (`workflowId`; none: the default). */
export function useSaveWorkflow(projectId: string, workflowId?: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (workflow: Workflow) =>
      api<Workflow>(`/projects/${projectId}/workflow${workflowId ? `?workflow=${workflowId}` : ""}`, {
        method: "PUT",
        body: workflow,
      }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

/** Adds a workflow to the project (from blocks, or a copy). */
export function useAddWorkflow(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (workflow: Workflow) => api<ProjectWorkflow>(`/projects/${projectId}/workflows`, { method: "POST", body: workflow }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

export function useSetDefaultWorkflow(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (workflowId: string) => api(`/projects/${projectId}/workflows/${workflowId}/default`, { method: "POST" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

/** Deletes a workflow; its tasks switch to `moveTo`. */
export function useDeleteWorkflow(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ workflowId, moveTo }: { workflowId: string; moveTo: string }) =>
      api(`/projects/${projectId}/workflows/${workflowId}?move_to=${moveTo}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["board", projectId] }),
  });
}

/** Moves a task to another of its project's workflows, to that one's first column. */
export function useSwitchWorkflow() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ taskId, workflowId }: { taskId: string; workflowId: string }) =>
      api<Task>(`/tasks/${taskId}/workflow`, { method: "POST", body: { workflow_id: workflowId } }),
    onSuccess: (task) => {
      storeTask(qc, task);
      void qc.invalidateQueries({ queryKey: ["story", task.id] });
    },
  });
}

// ----- Review: changes, diffs, files, comments

const wtPath = (projectId: string, worktreeId: string) => `/projects/${projectId}/worktrees/${worktreeId}`;

export const changesQuery = (projectId: string, worktreeId: string, scope: ReviewScope) =>
  queryOptions({
    queryKey: ["changes", worktreeId, scope],
    queryFn: () => api<Changes>(`${wtPath(projectId, worktreeId)}/changes?scope=${scope}`),
  });

export const diffQuery = (projectId: string, worktreeId: string, scope: ReviewScope, file: FileChange) =>
  queryOptions({
    queryKey: ["diff", worktreeId, scope, file.path, file.old_path],
    queryFn: () => {
      const q = new URLSearchParams({ scope, path: file.path });

      if (file.old_path) q.set("old_path", file.old_path);

      return api<FileDiff>(`${wtPath(projectId, worktreeId)}/diff?${q}`);
    },
  });

/** The files one commit changed. */
export const commitChangesQuery = (projectId: string, worktreeId: string, commit: string) =>
  queryOptions({
    queryKey: ["commit", worktreeId, commit],
    queryFn: () => api<FileChange[]>(`${wtPath(projectId, worktreeId)}/commits/${encodeURIComponent(commit)}`),
    staleTime: Infinity,
  });

/** One file's diff in one commit: a commit doesn't change. */
export const commitDiffQuery = (projectId: string, worktreeId: string, commit: string, file: FileChange) =>
  queryOptions({
    queryKey: ["commit-diff", worktreeId, commit, file.path, file.old_path],
    queryFn: () => {
      const q = new URLSearchParams({ commit, path: file.path });

      if (file.old_path) q.set("old_path", file.old_path);

      return api<FileDiff>(`${wtPath(projectId, worktreeId)}/diff?${q}`);
    },
    staleTime: Infinity,
  });

/** The commented file's diff as it was when the comment was written. */
export const keptDiffQuery = (projectId: string, worktreeId: string, commentId: string) =>
  queryOptions({
    queryKey: ["kept-diff", commentId],
    queryFn: () => api<KeptDiff>(`${wtPath(projectId, worktreeId)}/comments/${commentId}/diff`),
    staleTime: Infinity,
    retry: false,
  });

export const dirQuery = (projectId: string, worktreeId: string, path: string) =>
  queryOptions({
    queryKey: ["files", worktreeId, path],
    queryFn: () => api<DirEntry[]>(`${wtPath(projectId, worktreeId)}/files?path=${encodeURIComponent(path)}`),
  });

export const fileQuery = (projectId: string, worktreeId: string, path: string) =>
  queryOptions({
    queryKey: ["file", worktreeId, path],
    queryFn: () => api<FileContent>(`${wtPath(projectId, worktreeId)}/file?path=${encodeURIComponent(path)}`),
  });

export const commentsQuery = (projectId: string, worktreeId: string) =>
  queryOptions({
    queryKey: ["comments", worktreeId],
    queryFn: () => api<ReviewComment[]>(`${wtPath(projectId, worktreeId)}/comments`),
  });

export const draftsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["review-drafts", projectId],
    queryFn: () => api<Record<string, number>>(`/projects/${projectId}/review-drafts`),
  });

function useCommentMutation<V, R>(projectId: string, worktreeId: string, fn: (v: V) => Promise<R>) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: fn,
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["comments", worktreeId] });
      void qc.invalidateQueries({ queryKey: ["review-drafts", projectId] });
    },
  });
}

export const useAddComment = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, (body: { path: string; side: DiffSide; line: number; end_line?: number; line_text: string; body: string }) =>
    api<ReviewComment>(`${wtPath(projectId, worktreeId)}/comments`, { method: "POST", body }),
  );

export const useEditComment = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, ({ id, body }: { id: string; body: string }) =>
    api(`${wtPath(projectId, worktreeId)}/comments/${id}`, { method: "PATCH", body: { body } }),
  );

export const useDeleteComment = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, (id: string) =>
    api(`${wtPath(projectId, worktreeId)}/comments/${id}`, { method: "DELETE" }),
  );

export const useReplyToComment = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, ({ id, body }: { id: string; body: string }) =>
    api(`${wtPath(projectId, worktreeId)}/comments/${id}/replies`, { method: "POST", body: { body } }),
  );

/** Resolves a comment's thread, or opens it again. */
export const useResolveComment = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, ({ id, resolved }: { id: string; resolved: boolean }) =>
    api(`${wtPath(projectId, worktreeId)}/comments/${id}/resolve`, { method: resolved ? "POST" : "DELETE" }),
  );

export const useSendComments = (projectId: string, worktreeId: string) =>
  useCommentMutation(projectId, worktreeId, (sessionId: string) =>
    api<{ sent: number }>(`${wtPath(projectId, worktreeId)}/comments/send`, { method: "POST", body: { session_id: sessionId } }),
  );

// ----- Imports and task links

export const importsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["imports", projectId],
    queryFn: () => api<ImportSources>(`/projects/${projectId}/imports`),
  });

/** Where a connection's tracker sends its webhook deliveries, and their secret (for those who set it up). */
export const sourceWebhookQuery = (sourceId: string) =>
  queryOptions({
    queryKey: ["imports", "webhook", sourceId],
    queryFn: () => api<ImportWebhook>(`/imports/${sourceId}/webhook`),
  });

/** Folds a fresh source into the project's list. */
function storeSource(qc: ReturnType<typeof useQueryClient>, source: ImportSource) {
  qc.setQueryData(importsQuery(source.project_id).queryKey, (old) => {
    if (!old) return old;
    const exists = old.sources.some((s) => s.id === source.id);

    return {
      ...old,
      sources: exists ? old.sources.map((s) => (s.id === source.id ? source : s)) : [...old.sources, source],
    };
  });
}

export function useSaveSource(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, ...body }: ImportSourceInput & { id?: string }) =>
      id
        ? api<ImportSource>(`/imports/${id}`, { method: "PATCH", body })
        : api<ImportSource>(`/projects/${projectId}/imports`, { method: "POST", body }),
    onSuccess: (source, { id }) => {
      storeSource(qc, source);

      // A new source brings its issues now, not at the next poll; how it went shows on the source.
      if (!id && source.enabled) {
        api<ImportSource>(`/imports/${source.id}/sync`, { method: "POST" })
          .then((synced) => {
            storeSource(qc, synced);
            void qc.invalidateQueries({ queryKey: ["board", synced.project_id] });
          })
          .catch(() => void qc.invalidateQueries({ queryKey: ["imports", source.project_id] }));
      }
    },
  });
}

export function useDeleteSource(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api(`/imports/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["imports", projectId] }),
  });
}

export function useTestSource(projectId: string) {
  return useMutation({
    mutationFn: (body: ImportSourceInput & { source_id?: string }) =>
      api<{ ok: boolean; message: string }>(`/projects/${projectId}/imports/test`, { method: "POST", body }),
  });
}

/** The people a source's tracker named, and who they are here. */
export const importPeopleQuery = (sourceId: string) =>
  queryOptions({
    queryKey: ["import-people", sourceId],
    queryFn: () => api<ImportPerson[]>(`/imports/${sourceId}/people`),
  });

/** Sets who a tracker's person is here (null: nobody). */
export function useMapImportPerson(sourceId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ person, userId, auto = false }: { person: string; userId: string | null; auto?: boolean }) =>
      api<ImportPerson>(`/imports/${sourceId}/people/${encodeURIComponent(person)}`, {
        method: "PUT",
        body: { user_id: userId, auto },
      }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["import-people", sourceId] }),
  });
}

/** What the task's tracker has that local edits hold back; null when not imported. */
export const upstreamQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["upstream", taskId],
    queryFn: () => api<Upstream | null>(`/tasks/${taskId}/upstream`),
  });

/** Takes the tracker's value of a held field, or keeps the task's. */
export function useSettleUpstream(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: SettleUpstream) => api<Task>(`/tasks/${taskId}/upstream`, { method: "POST", body }),
    onSuccess: (task) => {
      storeTask(qc, task);
      void qc.invalidateQueries({ queryKey: ["upstream", taskId] });
      void qc.invalidateQueries({ queryKey: ["story", taskId] });
    },
  });
}

export function useSyncSource() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api<ImportSource>(`/imports/${id}/sync`, { method: "POST" }),
    onSuccess: (source) => {
      storeSource(qc, source);
      void qc.invalidateQueries({ queryKey: ["board", source.project_id] });
    },
  });
}

export function useAddLink() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ taskId, ...body }: { taskId: string; url: string; title?: string; kind?: LinkKind }) =>
      api<Task>(`/tasks/${taskId}/links`, { method: "POST", body }),
    onSuccess: (task) => storeTask(qc, task),
  });
}

export function useRemoveLink() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ taskId, linkId }: { taskId: string; linkId: string }) =>
      api<Task>(`/tasks/${taskId}/links/${linkId}`, { method: "DELETE" }),
    onSuccess: (task) => storeTask(qc, task),
  });
}

// ----- The assistant

export const assistantQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["assistant", projectId],
    queryFn: () => api<AssistantView>(`/projects/${projectId}/assistant`),
  });

/** The assistant on a task: its conversation, whether it watches, what waits for it. */
export const taskAssistantQuery = (taskId: string) =>
  queryOptions({
    queryKey: ["task-assistant", taskId],
    queryFn: () => api<TaskAssistantView>(`/tasks/${taskId}/assistant`),
  });

/** Writes to the assistant on a task: it starts, resumes or queues the message as needed. */
export function useMessageTaskAssistant(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: TaskAssistantMessage) =>
      api<TaskAssistantView>(`/tasks/${taskId}/assistant/messages`, { method: "POST", body }),
    onSuccess: (view) => {
      if (view.session) storeSession(qc, view.session);
      qc.setQueryData(taskAssistantQuery(taskId).queryKey, view);
    },
  });
}

/** Ends the assistant's conversation on a task and starts a new one. */
export function useNewTaskAssistantConversation(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: () => api<TaskAssistantView>(`/tasks/${taskId}/assistant/new`, { method: "POST" }),
    onSuccess: (view) => {
      if (view.session) storeSession(qc, view.session);
      qc.setQueryData(taskAssistantQuery(taskId).queryKey, view);
    },
  });
}

/** Starts a new conversation with the assistant on the board (stopping the running one). */
export function useStartAssistant(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: StartAssistant) => api<AgentSession>(`/projects/${projectId}/assistant`, { method: "POST", body, keepalive: true }),
    onSuccess: (session) => {
      storeSession(qc, session);
      qc.setQueryData(assistantQuery(projectId).queryKey, (old) => (old ? { ...old, session } : old));
    },
  });
}

export function useSaveAssistantSettings(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (settings: AssistantSettings) =>
      api<AssistantSettings>(`/projects/${projectId}/assistant/settings`, { method: "PUT", body: settings }),
    onSuccess: (settings) => qc.setQueryData(assistantQuery(projectId).queryKey, (old) => (old ? { ...old, settings } : old)),
  });
}

/** Answers the waiting workflow change: the assistant revises it. */
export function useReplyToProposal(projectId: string) {
  return useMutation({
    mutationFn: (text: string) =>
      api(`/projects/${projectId}/assistant/proposal/reply`, { method: "POST", body: { text } }),
  });
}

/**
 * Applies (`apply`) or discards the workflow change the assistant proposed;
 * `workflow`: as changed in the editor before it's applied.
 */
export function useDecideProposal(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ apply, workflow }: { apply: boolean; workflow?: Workflow }) =>
      api(`/projects/${projectId}/assistant/proposal`, apply ? { method: "POST", body: { workflow } satisfies ApplyProposal } : { method: "DELETE" }),
    onSuccess: () => {
      qc.setQueryData(assistantQuery(projectId).queryKey, (old) => (old ? { ...old, proposal: null } : old));
      void qc.invalidateQueries({ queryKey: ["board", projectId] });
    },
  });
}

export const notificationsQuery = queryOptions({
  queryKey: ["notifications"],
  queryFn: () => api<NotificationSettings>("/notifications"),
});

export function useSaveNotifications() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: SaveNotifications) => api<NotificationSettings>("/notifications", { method: "PUT", body }),
    onSuccess: (view) => qc.setQueryData(notificationsQuery.queryKey, view),
  });
}

/** Emails the user to check the server's email setup. */
/** Sends a test notice to one of your notification channels, with what you saved for it. */
export function useTestChannel() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api<void>(`/notifications/channels/${id}/test`, { method: "POST" }),
    // How it went shows on the channel either way.
    onSettled: () => qc.invalidateQueries({ queryKey: notificationsQuery.queryKey }),
  });
}

export function useTestEmail() {
  return useMutation({
    mutationFn: () => api<TestEmail>("/notifications/test-email", { method: "POST" }),
  });
}

/** One of a task's terminals, with the command to attach to it over SSH. */
export const taskTerminalQuery = (taskId: string, terminalId: string) =>
  queryOptions({
    queryKey: ["task-terminal", taskId, terminalId],
    queryFn: () => api<TaskTerminalView>(`/tasks/${taskId}/terminals/${terminalId}`),
  });

/** Opens a terminal on a task, in the project's sandbox when asked. */
export function useOpenTerminal(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (sandboxed: boolean) => api<TaskTerminal>(`/tasks/${taskId}/terminals`, { method: "POST", body: { sandboxed } }),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
      void qc.invalidateQueries({ queryKey: ["story", taskId] });
    },
  });
}

/** Closes a task's terminal; what it showed is kept on the task. */
export function useCloseTerminal(taskId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (terminalId: string) => api<TaskTerminal>(`/tasks/${taskId}/terminals/${terminalId}/close`, { method: "POST" }),
    onSettled: (_, __, terminalId) => {
      void qc.invalidateQueries({ queryKey: ["task", taskId] });
      void qc.invalidateQueries({ queryKey: ["story", taskId] });
      void qc.invalidateQueries({ queryKey: ["task-terminal", taskId, terminalId] });
    },
  });
}

/** Whether git knows who commits in each project: without it agents' commits fail. */
/** The installed plugins (the plugin managers'). */
export const pluginsQuery = queryOptions({
  queryKey: ["plugins"],
  queryFn: () => api<PluginInfo[]>("/plugins"),
});

/** What the person may do with plugins: manage them for everyone. */
export const pluginAccessQuery = queryOptions({
  queryKey: ["plugins", "access"],
  queryFn: () => api<PluginAccess>("/plugins/access"),
});

export const pluginLogQuery = (id: string) =>
  queryOptions({
    queryKey: ["plugins", id, "log"],
    queryFn: () => api<PluginLogLine[]>(`/plugins/${encodeURIComponent(id)}/log`),
  });

/** The plugins that come with Stithy which were removed here: Add a plugin offers them again. */
/** The trackers whose connections fail to sync (admins). */
export const failingConnectionsQuery = queryOptions({
  queryKey: ["plugins", "failing-connections"],
  queryFn: () => api<TrackerFailing[]>("/plugins/failing-connections"),
});

/** The tools plugins give agents: what a library agent or a step can leave out. */
export const agentToolsQuery = queryOptions({
  queryKey: ["plugins", "agent-tools"],
  queryFn: () => api<AgentToolGroup[]>("/agent-tools"),
});

/** The views of the plugins a project uses, for the board, its tasks and its pages. */
export const pluginViewsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["plugins", "views", projectId],
    queryFn: () => api<PluginView[]>(`/plugin-views?project=${projectId}`),
  });

/** The plugins' pages outside projects, for the menu. */
export const homeViewsQuery = queryOptions({
  queryKey: ["plugins", "views", "home"],
  queryFn: () => api<PluginView[]>("/plugin-views"),
});

/** What the catalogs offer, with what is installed of it and newer versions. */
export const marketplaceQuery = queryOptions({
  queryKey: ["plugins", "marketplace"],
  queryFn: () => api<Marketplace>("/marketplace"),
});

/** After a plugin changes: the list, the kinds of node the editors offer and the harnesses. */
function pluginsChanged(qc: QueryClient) {
  void qc.invalidateQueries({ queryKey: ["plugins"] });
  void qc.invalidateQueries({ queryKey: flowKindsQuery.queryKey });
  void qc.invalidateQueries({ queryKey: harnessesQuery.queryKey });
  // Loaded once before any page; it changes when a harness plugin comes or goes.
  void qc.refetchQueries({ queryKey: harnessCatalogQuery.queryKey });
}

/** Installs a plugin from a catalog, or updates it to a version; `allow`: the person saw what it asks and allows it. */
export function useInstallFromCatalog() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (req: InstallRequest) => api<PluginInfo>("/marketplace/install", { method: "POST", body: req }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** Reads the catalogs again; the updates that don't wait install. */
export function useRefreshMarketplace() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: () => api<Marketplace>("/marketplace/refresh", { method: "POST" }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** Adds a catalog's workflow or block to the library, installing the plugins it needs when asked. */
export function useAddToLibrary() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (req: AddRequest) => api<Added>("/marketplace/add", { method: "POST", body: req }),
    onSuccess: () => {
      pluginsChanged(qc);
      void qc.invalidateQueries({ queryKey: ["templates"] });
    },
  });
}

/** "Not now" to a newer version. */
export function useSkipUpdate() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, version }: { id: string; version: string }) => api<null>(`/plugins/${encodeURIComponent(id)}/skip`, { method: "POST", body: { version } }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** Goes back to the version before the last update. */
export function useGoBack() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api<PluginInfo>(`/plugins/${encodeURIComponent(id)}/back`, { method: "POST" }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** Uploads a `.stithy` package: a new plugin, or a newer version of one. */
export function useInstallPlugin() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (file: Blob) => installPlugin(file),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** The plugins that may act as the person, and those that ask to. */
export const delegationsQuery = queryOptions({
  queryKey: ["plugins", "delegations"],
  queryFn: () => api<Delegation[]>("/plugin-delegations"),
});

/** Lets a plugin act as oneself in `scopes`, or (none) takes it back. */
export function useDelegate() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, scopes }: { id: string; scopes: ApiScope[] }) => api<ApiScope[]>(`/plugins/${encodeURIComponent(id)}/delegation`, { method: "PUT", body: { scopes } }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["plugins", "delegations"] }),
  });
}

export function useGrantPlugin() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, granted, projects }: { id: string; granted: Permissions; projects?: string[] | null }) =>
      api<PluginInfo>(`/plugins/${encodeURIComponent(id)}/grant`, { method: "PUT", body: granted }).then((info) =>
        projects === undefined ? info : api<PluginInfo>(`/plugins/${encodeURIComponent(id)}/projects`, { method: "PUT", body: { projects } }),
      ),
    onSuccess: () => pluginsChanged(qc),
  });
}

export function useEnablePlugin() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api<PluginInfo>(`/plugins/${encodeURIComponent(id)}/enabled`, { method: "PUT", body: { enabled } }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** `projects`: null for every project. */
export function usePluginProjects() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, projects }: { id: string; projects: string[] | null }) => api<PluginInfo>(`/plugins/${encodeURIComponent(id)}/projects`, { method: "PUT", body: { projects } }),
    onSuccess: () => pluginsChanged(qc),
  });
}

/** What removing a plugin breaks. */
export const pluginRemovalQuery = (id: string) =>
  queryOptions({
    queryKey: ["plugins", "removal", id],
    queryFn: () => api<RemovalReport>(`/plugins/${encodeURIComponent(id)}/removal`),
    staleTime: 0,
  });

/** Removes a plugin; `deleteData`: what it kept goes too. */
export function useRemovePlugin() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ id, deleteData }: { id: string; deleteData: boolean }) => api<null>(`/plugins/${encodeURIComponent(id)}${deleteData ? "?delete_data=true" : ""}`, { method: "DELETE" }),
    onSuccess: () => pluginsChanged(qc),
  });
}

// Plugin collections: git repositories of plugins that Stithy keeps in step with their remote.

export const collectionsQuery = queryOptions({
  queryKey: ["plugin-collections"],
  queryFn: () => api<CollectionView[]>("/plugin-collections"),
});

export function useCreateCollection() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: NewPluginCollection) => api<CollectionView>("/plugin-collections", { method: "POST", body }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["plugin-collections"] }),
  });
}

/** Connects a collection to its remote, with its deploy key. */
export function useConnectCollection(id: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (url: string) => api<CollectionView>(`/plugin-collections/${id}/remote`, { method: "POST", body: { url } }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["plugin-collections"] }),
  });
}

export function useRemoveCollection() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (id: string) => api<void>(`/plugin-collections/${id}`, { method: "DELETE" }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["plugin-collections"] }),
  });
}

/** Makes a plugin in a collection, on the person's own branch for it. */
export function useNewCollectionPlugin(collection: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: NewCollectionPlugin) => api<MadePlugin>(`/plugin-collections/${collection}/plugins`, { method: "POST", body }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["plugin-collections"] }),
  });
}

/** Starts a session that develops a collection's plugin. */
export function useStartPluginSession(collection: string, plugin: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: StartPluginSession) => api<AgentSession>(`/plugin-collections/${collection}/plugins/${plugin}/sessions`, { method: "POST", body }),
    onSuccess: (session) => {
      void qc.invalidateQueries({ queryKey: ["sessions", session.project_id] });
      void qc.invalidateQueries({ queryKey: ["plugin-collections"] });
    },
  });
}

/** Shows the person their working copy of a collection's plugin, or (`on: false`) the installed version again. */
export function useDevelopPlugin(collection: string, plugin: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (on: boolean) => api<void>(`/plugin-collections/${collection}/plugins/${plugin}/develop`, { method: on ? "PUT" : "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["plugins", "views"] });
      void qc.invalidateQueries({ queryKey: ["plugin-collections"] });
    },
  });
}

/** Installs the person's working copy for everyone to try, again as it changes; or (`on: false`) stops that. */
export function useTryPlugin(collection: string, plugin: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (on: boolean) => api<void>(`/plugin-collections/${collection}/plugins/${plugin}/trial`, { method: on ? "PUT" : "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["plugin-collections"] });
      void qc.invalidateQueries({ queryKey: ["plugins"] });
    },
  });
}

/** Releases the person's working copy of a collection's plugin. */
export function useReleasePlugin(collection: string, plugin: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: ReleasePlugin) => api<PluginReleased>(`/plugin-collections/${collection}/plugins/${plugin}/release`, { method: "POST", body }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["plugin-collections"] });
      void qc.invalidateQueries({ queryKey: ["plugins"] });
    },
  });
}

/** Adds a plugin collection's plugin for the collection's people: each turns it on for themselves. */
export function useAddForPeople() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (req: AddForPeople) => api<PluginInfo>("/marketplace/add-for-people", { method: "POST", body: req }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["marketplace"] });
      void qc.invalidateQueries({ queryKey: ["plugins"] });
    },
  });
}
