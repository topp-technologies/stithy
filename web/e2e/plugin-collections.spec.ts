import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { e2eEnv } from "./env";
import { expect, test } from "./fixtures";
import { git } from "./repos";

// Marketplace → Development: a plugin collection starts on this server alone,
// gets a remote (an empty repository takes the collection), and is never a
// project anyone sees.
test("a plugin collection is made, connected to a remote and removed", async ({ page, shot }, info) => {
  const name = `Tools ${info.project.name} ${process.pid}`;
  const remote = join(e2eEnv("PROJECTS"), `collection-${info.project.name}-${process.pid}.git`);
  mkdirSync(remote, { recursive: true });
  git(remote, "init", "-q", "--bare", "-b", "main");

  await page.goto("/marketplace/develop");
  await expect(page.getByRole("heading", { name: "Development" })).toBeVisible();
  await page.getByRole("button", { name: "New collection" }).click();
  const making = page.getByRole("dialog", { name: "New collection" });
  await making.getByLabel("Name").fill(name);
  await making.getByRole("button", { name: "Make it" }).click();
  await expect(making).toBeHidden();

  const card = page.getByRole("listitem", { name });
  await expect(card).toContainText("On this server alone");
  await expect(card).toContainText("No plugin in it yet.");

  // The deploy key to add, and the address: an empty repository gets the collection.
  await card.getByRole("button", { name: "Connect a remote…" }).click();
  const connect = page.getByRole("dialog", { name: `Connect ${name}` });
  await expect(connect.getByText(/^ssh-ed25519 /)).toBeVisible();
  await shot("collection-connect");
  await connect.getByLabel("Its SSH address:").fill(remote);
  await connect.getByRole("button", { name: "Connect" }).click();
  await expect(connect).toBeHidden();
  await expect(card).toContainText(remote);
  expect(git(remote, "show", "main:stithy-collection.toml")).toContain(name);

  // Not a project.
  await page.goto("/projects");
  await expect(page.getByText(name)).toHaveCount(0);

  // Removed from Stithy; the remote keeps it.
  await page.goto("/marketplace/develop");
  await card.getByRole("button", { name: `More for ${name}` }).click();
  await page.getByRole("menuitem", { name: "Remove…" }).click();
  const removing = page.getByRole("dialog", { name: `Remove ${name}?` });
  await expect(removing).toContainText("The remote keeps everything");
  await removing.getByRole("button", { name: "Remove" }).click();
  await expect(card).toHaveCount(0);
  expect(git(remote, "rev-parse", "main").trim()).toMatch(/^[0-9a-f]{40}$/);
});
