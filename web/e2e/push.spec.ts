import { createDecipheriv, createECDH, createHmac, randomBytes } from "node:crypto";
import { createServer, type IncomingHttpHeaders } from "node:http";

import { expect, test, serverPort } from "./fixtures";

// The headless shell reports notifications as denied; the full Chromium (new headless) doesn't.
test.use({ permissions: ["notifications"], channel: "chromium" });

interface Received {
  headers: IncomingHttpHeaders;
  body: Buffer;
}

/** A stand-in for a browser push service on loopback (the daemon runs with --dev). */
async function mockPushService() {
  const received: Received[] = [];

  const server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (c: Buffer) => chunks.push(c));
    req.on("end", () => {
      received.push({ headers: req.headers, body: Buffer.concat(chunks) });
      res.writeHead(201).end();
    });
  });

  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const port = serverPort(server);

  return { url: `http://127.0.0.1:${port}/push/${randomBytes(8).toString("hex")}`, received, close: () => server.close() };
}

const hmac = (key: Buffer, data: Buffer) => createHmac("sha256", key).update(data).digest();

/** Decrypts an RFC 8291 (aes128gcm) message as the browser would. */
function decrypt(body: Buffer, browser: ReturnType<typeof createECDH>, auth: Buffer): string {
  const salt = body.subarray(0, 16);
  const idlen = body.readUInt8(20);
  const serverKey = body.subarray(21, 21 + idlen);
  const data = body.subarray(21 + idlen);
  const shared = browser.computeSecret(serverKey);
  const info = Buffer.concat([Buffer.from("WebPush: info\0"), browser.getPublicKey(), serverKey, Buffer.from([1])]);
  const ikm = hmac(hmac(auth, shared), info);
  const prk = hmac(salt, ikm);
  const cek = hmac(prk, Buffer.from("Content-Encoding: aes128gcm\0\x01")).subarray(0, 16);
  const nonce = hmac(prk, Buffer.from("Content-Encoding: nonce\0\x01")).subarray(0, 12);
  const decipher = createDecipheriv("aes-128-gcm", cek, nonce);
  decipher.setAuthTag(data.subarray(data.length - 16));
  const padded = Buffer.concat([decipher.update(data.subarray(0, data.length - 16)), decipher.final()]);
  // The last record ends with a 0x02 delimiter, then optional zero padding.
  let end = padded.length - 1;

  while (end > 0 && padded[end] === 0) end--;

  return padded.subarray(0, end).toString("utf8");
}

test("notifications: turn on, send a test, the service worker shows it", async ({ page, api, shot }) => {
  const push = await mockPushService();
  const browser = createECDH("prime256v1");
  browser.generateKeys();
  const auth = randomBytes(16);

  // Headless Chromium has no push service; stand in for the browser's side of
  // the subscription with our own keys, pointing at the mock.
  await page.addInitScript(
    ({ endpoint, p256dh, authKey }) => {
      let current: PushSubscription | null = null;
      PushManager.prototype.getSubscription = async () => current;
      PushManager.prototype.subscribe = async (options?: PushSubscriptionOptionsInit) => {
        // SAFETY: the app subscribes with its VAPID key as bytes.
        const key = options?.applicationServerKey as Uint8Array;
        current = {
          endpoint,
          expirationTime: null,
          options: { userVisibleOnly: true, applicationServerKey: key.slice().buffer },
          getKey: () => null,
          toJSON: () => ({ endpoint, expirationTime: null, keys: { p256dh, auth: authKey } }),
          unsubscribe: async () => ((current = null), true),
        };

        return current;
      };
    },
    {
      endpoint: push.url,
      p256dh: browser.getPublicKey().toString("base64url"),
      authKey: auth.toString("base64url"),
    },
  );

  try {
    await page.goto("/settings/notifications");
    await expect(page.getByText("Off for this device")).toBeVisible();
    await page.getByRole("button", { name: "Turn on" }).click();
    await expect(page.getByText("On for this device")).toBeVisible();
    await page.getByRole("button", { name: "Send a test", exact: true }).click();
    await expect(page.getByRole("status")).toContainText(/Sent to \d+ devices?/);
    await page.getByRole("heading", { level: 1, name: "Notifications" }).scrollIntoViewIfNeeded();
    await shot("settings-notifications-on");

    // The daemon posted an encrypted, VAPID-signed message to the push service.
    // (Tests running alongside may send their own test to this device too.)
    await expect.poll(() => push.received.length).toBeGreaterThanOrEqual(1);
    const { headers, body } = push.received[0]!;
    expect(headers["content-encoding"]).toBe("aes128gcm");
    const { public_key } = await api.call<{ public_key: string }>("GET", "/push/key");
    expect(headers.authorization).toMatch(new RegExp(`^vapid t=[\\w-]+\\.[\\w-]+\\.[\\w-]+, k=${public_key}$`));
    const payload = decrypt(body, browser, auth);
    expect(JSON.parse(payload)).toMatchObject({ title: "Notifications work", url: "/settings/notifications" });

    // Hand the message to the service worker as the push service would.
    const cdp = await page.context().newCDPSession(page);

    const registrationId = new Promise<string>((done) =>
      cdp.on("ServiceWorker.workerRegistrationUpdated", ({ registrations }) => {
        const reg = registrations.find((r) => !r.isDeleted);

        if (reg) done(reg.registrationId);
      }),
    );

    await cdp.send("ServiceWorker.enable");
    await cdp.send("ServiceWorker.deliverPushMessage", {
      origin: new URL(page.url()).origin,
      registrationId: await registrationId,
      data: payload,
    });
    await expect
      .poll(() =>
        page.evaluate(async () => {
          const reg = await navigator.serviceWorker.ready;

          return (await reg.getNotifications()).map((n) => ({ title: n.title, body: n.body, tag: n.tag, url: n.data?.url }));
        }),
      )
      .toContainEqual({
        title: "Notifications work",
        body: "Stithy will tell you here when an agent needs you.",
        tag: "test",
        url: "/settings/notifications",
      });

    await page.getByRole("button", { name: "Turn off" }).click();
    await expect(page.getByText("Off for this device")).toBeVisible();
    await shot("settings-notifications-off");
  } finally {
    push.close();
  }
});

test("notifications: blocked permission is explained", async ({ page, shot }) => {
  await page.addInitScript(() => {
    Object.defineProperty(Notification, "permission", { get: () => "denied" });
  });
  await page.goto("/settings/notifications");
  await expect(page.getByText("Notifications are blocked for this site.")).toBeVisible();
  await page.getByRole("heading", { level: 1, name: "Notifications" }).scrollIntoViewIfNeeded();
  await shot("settings-notifications-blocked");
});
