import type { Raw } from "./parse";

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    /** For `refused`: what the target state's gates said. */
    readonly refusal?: MoveRefusal,
  ) {
    super(message);
  }
}

let csrfToken: string | null = null;

/** Set from the session; sent on every state-changing request. */
export function setCsrfToken(token: string | null) {
  csrfToken = token;
}

/** How a request reaches the server some other way: a plugin's view sends it through its frame's bridge. */
export type Transport = (path: string, init: { method: string; body?: Raw }) => Promise<Raw>;

let transport: Transport | null = null;

/** Sends every request through `t` from now on (a view in a plugin's frame). */
export function setTransport(t: Transport) {
  transport = t;
}

/** `keepalive`: the request goes on when the page is left or closed (a message just sent). */
export async function api<T>(path: string, init: { method?: string; body?: Raw; keepalive?: boolean } = {}): Promise<T> {
  const method = init.method ?? "GET";

  if (transport) {
    const answer = await transport(path, { method, body: init.body });

    // SAFETY: the answer of the endpoint the transport reached; T is its type, as for fetch below.
    return answer as T;
  }

  const headers: Record<string, string> = {};

  if (init.body !== undefined) headers["content-type"] = "application/json";

  if (method !== "GET" && csrfToken) headers["x-csrf-token"] = csrfToken;

  const body = init.body === undefined ? undefined : JSON.stringify(init.body);

  const res = await fetch(`/api${path}`, {
    method,
    headers,
    credentials: "same-origin",
    // Browsers refuse a keepalive body over 64 KB: a longer one goes as usual.
    keepalive: !!init.keepalive && (body?.length ?? 0) < 60_000,
    body,
  });

  const data = await res.json().catch(() => null);

  if (!res.ok) {
    throw new ApiError(res.status, data?.error ?? "error", data?.message ?? res.statusText, data?.refusal);
  }

  // SAFETY: the server's answer to this endpoint; T is its type from the bindings generated from the server's.
  return data as T;
}

// The API's types, generated from the daemon's Rust types (see crates/stithyd/src/http/routes/bindings.rs).
export type * from "./gen";

import type { AppEvent, HarnessId, MoveRefusal, PluginInfo, Step, Upload } from "./gen";

/** Live updates from `/ws`; `resync` asks to refetch everything after missed events. */
export type ServerEvent = AppEvent | { type: "resync" };

export type StepType = Step["type"];

/** Pref `model_policy`: per harness, the models sessions may use and the default. */
export type ModelPolicy = Partial<Record<HarnessId, { allowed?: string[]; default?: string | null }>>;

/** Uploads a file to the project, reporting progress (0–1). */
export function uploadFile(projectId: string, file: File, onProgress: (done: number) => void, signal: AbortSignal): Promise<Upload> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/projects/${projectId}/uploads?name=${encodeURIComponent(file.name || "file")}`);
    xhr.withCredentials = true;

    if (csrfToken) xhr.setRequestHeader("x-csrf-token", csrfToken);
    xhr.setRequestHeader("content-type", file.type || "application/octet-stream");
    xhr.upload.onprogress = (e) => e.lengthComputable && onProgress(e.loaded / e.total);
    xhr.onload = () => {
      let data: (Upload & { error?: string; message?: string }) | null = null;

      try {
        data = JSON.parse(xhr.responseText);
      } catch {
        // Not JSON, e.g. a proxy's error page.
      }

      if (xhr.status >= 200 && xhr.status < 300 && data) resolve(data);
      else if (xhr.status === 413) reject(new ApiError(413, "too_large", "The file is too large."));
      else reject(new ApiError(xhr.status, data?.error ?? "error", data?.message ?? xhr.statusText));
    };

    xhr.onerror = () => reject(new ApiError(0, "network", "The upload failed."));
    xhr.onabort = () => reject(new DOMException("Aborted", "AbortError"));
    signal.addEventListener("abort", () => xhr.abort());
    xhr.send(file);
  });
}

/** Sends one's own picture (an image's bytes); its new version. */
export async function sendPicture(picture: Blob): Promise<{ version: number }> {
  const headers = new Headers({ "content-type": picture.type || "application/octet-stream" });

  if (csrfToken) headers.set("x-csrf-token", csrfToken);
  const res = await fetch("/api/auth/me/avatar", { method: "PUT", headers, credentials: "same-origin", body: picture });
  const data = await res.json().catch(() => null);

  if (!res.ok) throw new ApiError(res.status, data?.error ?? "error", data?.message ?? res.statusText);

  // SAFETY: the server's answer to this endpoint.
  return data as { version: number };
}

/** Uploads a `.stithy` package: for everyone (`/plugins`), or another path that takes one (a person's own). */
export async function installPlugin<T = PluginInfo>(file: Blob, path = "/plugins"): Promise<T> {
  const headers = new Headers({ "content-type": "application/octet-stream" });

  if (csrfToken) headers.set("x-csrf-token", csrfToken);
  const res = await fetch(`/api${path}`, { method: "POST", headers, credentials: "same-origin", body: file });
  const data = await res.json().catch(() => null);

  if (res.status === 413) throw new ApiError(413, "too_large", "The package is too large (32 MiB at most).");

  if (!res.ok) throw new ApiError(res.status, data?.error ?? "error", data?.message ?? res.statusText);

  // SAFETY: the server's answer to the endpoint the caller named.
  return data as T;
}

/** Image types shown in the page (others are downloaded). */
export const isPicture = (mediaType: string) => ["image/png", "image/jpeg", "image/gif", "image/webp"].includes(mediaType);
