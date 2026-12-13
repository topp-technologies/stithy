import { api, ApiError } from "./api";
import { fields, text } from "./parse";

/** Registers the service worker (notifications) and follows its "open this page" requests. */
export function registerServiceWorker(navigate: (url: string) => void) {
  if (!("serviceWorker" in navigator) || !window.isSecureContext) return;
  navigator.serviceWorker.register("/sw.js").catch(() => {
    // Without it there are just no notifications.
  });
  navigator.serviceWorker.addEventListener("message", (e: MessageEvent) => {
    const data = fields(e.data);
    const url = text(data?.url);

    if (data?.type === "navigate" && url?.startsWith("/")) navigate(url);
  });
  navigator.serviceWorker.startMessages();
}

export type PushSupport =
  | "supported"
  /** Plain http on a non-local address. */
  | "insecure"
  /** iOS/iPadOS outside of an app added to the home screen. */
  | "ios-browser"
  | "unsupported";

export function pushSupport(): PushSupport {
  if (!window.isSecureContext) return "insecure";
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  const standalone = window.matchMedia("(display-mode: standalone)").matches || ("standalone" in navigator && navigator.standalone === true);

  if (!("serviceWorker" in navigator) || !("PushManager" in window) || !("Notification" in window)) {
    return ios && !standalone ? "ios-browser" : "unsupported";
  }

  return "supported";
}

function keyBytes(base64url: string): Uint8Array<ArrayBuffer> {
  const base64 = base64url.replace(/-/g, "+").replace(/_/g, "/");
  const raw = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));

  return Uint8Array.from(raw, (c) => c.charCodeAt(0));
}

function sameKey(a: ArrayBuffer | null | undefined, b: Uint8Array) {
  if (!a || a.byteLength !== b.length) return false;
  const view = new Uint8Array(a);

  return view.every((v, i) => v === b[i]);
}

async function registration() {
  await navigator.serviceWorker.register("/sw.js");

  return navigator.serviceWorker.ready;
}

/** This browser's subscription, if notifications are on. */
export async function currentSubscription(): Promise<PushSubscription | null> {
  const reg = await navigator.serviceWorker.getRegistration("/");

  return (await reg?.pushManager.getSubscription()) ?? null;
}

async function send(sub: PushSubscription) {
  await api("/push/subscriptions", { method: "POST", body: sub.toJSON() });
}

/** Asks for permission and subscribes this browser. */
export async function enablePush(): Promise<PushSubscription> {
  const permission = await Notification.requestPermission();

  if (permission !== "granted") throw new Error(permission === "denied" ? "denied" : "dismissed");
  const reg = await registration();
  const { public_key } = await api<{ public_key: string }>("/push/key");
  const key = keyBytes(public_key);
  let sub = await reg.pushManager.getSubscription();

  if (sub && !sameKey(sub.options.applicationServerKey, key)) {
    await sub.unsubscribe();
    sub = null;
  }

  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  await send(sub);

  return sub;
}

/** Re-registers an existing subscription with the server (it may have dropped it, or the key changed). */
export async function syncPush(sub: PushSubscription) {
  const { public_key } = await api<{ public_key: string }>("/push/key");

  if (!sameKey(sub.options.applicationServerKey, keyBytes(public_key))) return enablePush();
  await send(sub);

  return sub;
}

export async function disablePush(sub: PushSubscription) {
  const endpoint = sub.endpoint;
  await sub.unsubscribe();

  try {
    await api("/push/subscriptions", { method: "DELETE", body: { endpoint } });
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
  }
}

export async function sendTestPush(): Promise<number> {
  return (await api<{ delivered: number }>("/push/test", { method: "POST" })).delivered;
}
