import { queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";

import { api, type ProjectRole, type User } from "@/api";
import type { MemberList } from "@/gen/MemberList";

// Administering several users, and project members.

export function useCreateUser() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: { username: string; password?: string; display_name?: string; is_admin: boolean; service?: boolean }) =>
      api<User>("/users", { method: "POST", body }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["users"] });
      // Whether several people sign in (what is about others shows then).
      void qc.invalidateQueries({ queryKey: ["system"] });
    },
  });
}

export function useUpdateUser() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({
      id,
      ...body
    }: {
      id: string;
      display_name?: string;
      is_admin?: boolean;
      disabled?: boolean;
      /** An empty string removes it. */
    }) =>
      api<User>(`/users/${id}`, { method: "PATCH", body }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["users"] });
      // Whether several people sign in (what is about others shows then).
      void qc.invalidateQueries({ queryKey: ["system"] });
    },
  });
}

export function useResetPassword() {
  return useMutation({
    mutationFn: ({ id, password }: { id: string; password: string }) =>
      api(`/users/${id}/password`, { method: "POST", body: { password } }),
  });
}

export const membersQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["members", projectId],
    queryFn: () => api<MemberList>(`/projects/${projectId}/members`),
  });

export function useSetMember(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: ({ userId, role }: { userId: string; role: ProjectRole }) =>
      api(`/projects/${projectId}/members/${userId}`, { method: "PUT", body: { role } }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["members", projectId] });
      void qc.invalidateQueries({ queryKey: ["projects"] });
    },
  });
}

export function useRemoveMember(projectId: string) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (userId: string) => api(`/projects/${projectId}/members/${userId}`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["members", projectId] });
      void qc.invalidateQueries({ queryKey: ["projects"] });
    },
  });
}
