import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { api, sendPicture, type SessionInfo, type User, type UserView } from "./api";
import { sessionQuery } from "./auth";

/** All users for admins; the enabled ones for everyone else. */
export const usersQuery = queryOptions({
  queryKey: ["users"],
  queryFn: () => api<UserView[]>("/users"),
  staleTime: 60_000,
});

export const displayName = (u: Pick<User, "username" | "display_name">) => u.display_name || u.username;

/** Someone as named on hover: "Anna Berg · anna", or the username alone. */
export const fullName = (u: Pick<User, "username" | "display_name">) =>
  u.display_name && u.display_name !== u.username ? `${u.display_name} · ${u.username}` : u.username;

/** Who has a picture: user id → its version. */
export const avatarsQuery = queryOptions({
  queryKey: ["avatars"],
  queryFn: () => api<Record<string, number>>("/avatars"),
  staleTime: 60_000,
});

/** A picture of oneself, made a small square first; null removes it. */
export function useSetPicture() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: async (file: File | null) => {
      if (!file) return api("/auth/me/avatar", { method: "DELETE" });

      return sendPicture(await square(file, 256));
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["avatars"] }),
  });
}

/** The middle square of a picture, `size` pixels wide, as WebP (PNG where a browser can't). */
async function square(file: File, size: number): Promise<Blob> {
  const image = await createImageBitmap(file);
  const side = Math.min(image.width, image.height);
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  canvas.getContext("2d")?.drawImage(image, (image.width - side) / 2, (image.height - side) / 2, side, side, 0, 0, size, size);
  image.close();

  return new Promise((resolve, reject) =>
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("The picture couldn't be read."))), "image/webp", 0.9),
  );
}

/** Maps a username to its display name (falls back to the username). */
export function useUserName() {
  const users = useQuery(usersQuery);

  return (username: string) => {
    const user = users.data?.find((u) => u.username === username);

    return user ? displayName(user) : username;
  };
}

export function useUpdateAccount() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (body: { display_name: string }) => api<User>("/auth/me", { method: "PATCH", body }),
    onSuccess: (user) => {
      qc.setQueryData(sessionQuery.queryKey, (old: SessionInfo | null | undefined) => (old ? { ...old, user } : old));
      void qc.invalidateQueries({ queryKey: ["users"] });
    },
  });
}

export function useChangePassword() {
  return useMutation({
    mutationFn: (body: { current_password: string; new_password: string }) =>
      api("/auth/password", { method: "POST", body }),
  });
}
