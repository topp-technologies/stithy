import { queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "./api";
import type { PairingCode } from "./gen/PairingCode";
import type { RunnerInfo } from "./gen/RunnerInfo";

/** The person's runners: machines of theirs their agents run on. */
export const runnersQuery = queryOptions({
  queryKey: ["runners", "mine"],
  queryFn: () => api<RunnerInfo[]>("/runners"),
});

/** Everyone's runners, for admins. */
export const allRunnersQuery = queryOptions({
  queryKey: ["runners", "all"],
  queryFn: () => api<RunnerInfo[]>("/runners/all"),
});

function useRunnerMutation<T, A>(fn: (args: A) => Promise<T>) {
  const qc = useQueryClient();

  return useMutation({ mutationFn: fn, onSuccess: () => qc.invalidateQueries({ queryKey: ["runners"] }) });
}

/** A one-time code that pairs a runner: one's own, or (for admins) a service account's. */
export function usePairingCode() {
  return useMutation({ mutationFn: (userId?: string) => api<PairingCode>("/runners/code", { method: "POST", body: { user_id: userId ?? null } }) });
}

export function useRenameRunner() {
  return useRunnerMutation(({ id, name }: { id: string; name: string }) => api<RunnerInfo>(`/runners/${id}`, { method: "PATCH", body: { name } }));
}

export function useDefaultRunner() {
  return useRunnerMutation((id: string) => api<RunnerInfo[]>(`/runners/${id}/default`, { method: "POST" }));
}

export function useRevokeRunner() {
  return useRunnerMutation((id: string) => api<null>(`/runners/${id}`, { method: "DELETE" }));
}

/** The command that connects a machine with a code. */
export function connectCommand(code: string): string {
  return `stithyd runner connect ${window.location.origin} --code ${code}`;
}
