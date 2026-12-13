// Stithy's service worker: shows Web Push notifications and opens their page
// on click. It doesn't cache or intercept requests.

self.addEventListener("install", () => self.skipWaiting());

self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("push", (event) => {
  let data = {};

  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { body: event.data ? event.data.text() : "" };
  }

  event.waitUntil(
    self.registration.showNotification(data.title || "Stithy", {
      body: data.body || "",
      tag: data.tag || undefined,
      // A newer notification for the same session alerts again.
      renotify: !!data.tag,
      icon: "/icon-192.png",
      badge: "/badge-96.png",
      data: { url: data.url || "/" },
      actions: [{ action: "open", title: "Open" }],
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = new URL(event.notification.data?.url || "/", self.location.origin);

  if (url.origin !== self.location.origin) return;
  event.waitUntil(open(url.href));
});

async function open(href) {
  const windows = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
  const same = windows.find((w) => w.url === href);

  if (same) return same.focus();
  const any = windows[0];

  if (any) {
    // The app navigates itself, without reloading.
    any.postMessage({ type: "navigate", url: href.slice(self.location.origin.length) });

    return any.focus();
  }

  return self.clients.openWindow(href);
}
