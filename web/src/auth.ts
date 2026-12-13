import { queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";

import { api, ApiError, setCsrfToken, type SessionInfo } from "./api";

/** The current session, or null when logged out. */
export const sessionQuery = queryOptions({
  queryKey: ["session"],
  queryFn: async (): Promise<SessionInfo | null> => {
    try {
      const info = await api<SessionInfo>("/auth/me");
      setCsrfToken(info.csrf_token);

      return info;
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) {
        setCsrfToken(null);

        return null;
      }

      throw e;
    }
  },
  staleTime: 60_000,
});

export function useLogin() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (vars: { username: string; password: string; remember: boolean }) =>
      api<SessionInfo>("/auth/login", { method: "POST", body: vars }),
    onSuccess: (info) => {
      setCsrfToken(info.csrf_token);
      // Nothing of whoever was signed in before (an expired session, another account) stays.
      qc.clear();
      qc.setQueryData(sessionQuery.queryKey, info);
    },
  });
}

export function useLogout() {
  const qc = useQueryClient();
  const navigate = useNavigate();

  return useMutation({
    mutationFn: () => api("/auth/logout", { method: "POST" }),
    onSettled: () => {
      setCsrfToken(null);
      qc.clear();
      void navigate({ to: "/login" });
    },
  });
}
