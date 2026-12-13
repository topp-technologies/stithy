import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, installedCard, test } from "./fixtures";
import { serverPort } from "./net";
import { ownDaemon } from "./own-daemon";
import { pack } from "./package";

const here = dirname(fileURLToPath(import.meta.url));

/** The test channel: posts each notice to the `url` of a person's settings. */
const CHANNEL = join(here, "../../target/plugins/wasm32-wasip2/release/fixture_channel.wasm");

const MANIFEST = `id = "pager"
name = "Pager"
version = "1.0.0"
description = "Pages you."
author = "The tests"

[channel]
schema = { type = "object", properties = { url = { type = "string", title = "Send to", description = "The pager's address." }, token = { type = "string", title = "Token", format = "password" } }, required = ["url"] }

[permissions]
http = ["localhost"]
private_network = true
`;

// A person's notification settings change here, so on a daemon of the test's own.
test("a notification channel plugin is turned on in Notifications, set up there, and a test arrives", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;
  const notices: { body: string; auth?: string }[] = [];

  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk: Buffer) => (body += chunk.toString()));
    req.on("end", () => {
      notices.push({ body, auth: req.headers.authorization });
      res.writeHead(200).end("ok");
    });
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  try {
    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "pager.stithy", mimeType: "application/octet-stream", buffer: pack(MANIFEST, readFileSync(CHANNEL)) });
    const allow = p.getByRole("dialog", { name: "Allow Pager?" });
    await expect(allow).toContainText("It sends there the notices people turn it on for");
    await allow.getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.locator("body")).toContainText("● running");
    await expect(p.getByRole("region", { name: "What it adds" })).toContainText("A notification channel");
    await expect(p.getByRole("button", { name: /Used in/ })).toHaveCount(0);
    await p.goto("/marketplace/installed");
    await expect(installedCard(p, "Pager")).toContainText("A notification channel");

    await p.goto("/settings/notifications");
    const pager = p.getByRole("region", { name: "Pager" });
    await pager.getByRole("checkbox", { name: /Send to Pager too/ }).check();
    await pager.getByLabel("Send to *").fill(`http://localhost:${serverPort(server)}/page`);
    await pager.getByLabel("Token").fill("xoxb-1");
    await expect(pager.getByRole("checkbox", { name: "An agent asks" })).toBeChecked();
    await p.getByRole("button", { name: "Save notification settings" }).click();
    await expect(p.getByRole("status").filter({ hasText: "Saved" })).toBeVisible();
    // The token is kept sealed: it isn't shown again, it can be replaced.
    await expect(pager).toContainText("•••• set");
    await expect(pager.getByRole("button", { name: "Replace" })).toBeVisible();
    await expect(p.getByText("xoxb-1")).toHaveCount(0);

    await pager.getByRole("button", { name: "Send a test" }).click();
    await expect(pager.getByRole("status")).toContainText("Last sent");
    expect(notices).toHaveLength(1);
    expect(notices).toEqual([{ body: expect.stringContaining("Stithy: a test"), auth: "Bearer xoxb-1" }]);
    await shot("notification-channel", p);
  } finally {
    server.close();
    await own.close();
  }
});
