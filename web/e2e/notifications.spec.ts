import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { expect, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";

/** The emails the daemon's sendmail stand-in kept (see global-setup.ts). */
function mails(): string[] {
  const dir = process.env.STITHY_E2E_MAIL!;

  return readdirSync(dir).map((f) => readFileSync(join(dir, f), "utf8"));
}

test("notification emails: an address, what to hear about, a test email", async ({ browser, page: like, shot }) => {
  // A daemon of its own: the settings are the user's, and other tests run alongside.
  const { page, close } = await ownDaemon(browser, like);

  try {
    await settings(page, shot);
  } finally {
    await close();
  }
});

async function settings(page: Page, shot: (name: string, page?: Page) => Promise<void>) {
  await page.goto("/settings/notifications");
  const email = page.getByRole("region", { name: "Email" });
  await expect(email.getByLabel("Address")).toBeVisible();

  // Push and email share what they tell about.
  const stuck = page.getByLabel(/An agent seems stuck/);
  await expect(stuck).toBeChecked();
  await stuck.uncheck();

  // Email needs an address.
  await email.getByLabel("Email me what waits for me").check();
  await page.getByRole("button", { name: "Save notification settings" }).click();
  await expect(page.getByRole("alert")).toContainText("enter the address to email");
  await email.getByLabel("Address").fill("ada@example.com");
  await email.getByLabel("After (minutes)").fill("5");
  await page.getByRole("button", { name: "Save notification settings" }).click();
  await expect(page.getByRole("button", { name: "Save notification settings" })).toBeHidden();

  // Kept.
  await page.reload();
  await expect(email.getByLabel("Address")).toHaveValue("ada@example.com");
  await expect(email.getByLabel("After (minutes)")).toHaveValue("5");
  await expect(page.getByLabel(/An agent seems stuck/)).not.toBeChecked();
  await expect(email.getByText(/links in emails need/)).toBeVisible();

  const before = mails().length;
  await page.getByRole("button", { name: "Send a test email" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Sent to ada@example.com" })).toBeVisible();
  await email.scrollIntoViewIfNeeded();
  await shot("settings-email", page);
  await expect.poll(() => mails().length).toBeGreaterThan(before);
  const sent = mails().find((m) => m.includes("Subject: Stithy can email you"));
  expect(sent).toContain("To: ada@example.com");
}
