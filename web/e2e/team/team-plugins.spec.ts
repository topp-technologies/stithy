import { e2eEnv } from "../env";
import { choose, expect, isPhone, test } from "../fixtures";
import { packViews } from "../package";

// Plugins for a team: a member adds a plugin for themselves and turns
// it on; an admin names who manages plugins, sees people's own and turns
// one off for everyone.

let added = 0;

test("a member's own plugin, the plugin managers, and turning one off for everyone", async ({ page, browser, project, api, shot }) => {
  // Its own word in it: other specs name their people the same way, in the same worker.
  const run = `own-${process.pid}-${++added}-${test.info().project.name}`;
  const username = `mara-${run}`;
  const password = "maras-password-1";
  const mara = await api.call<{ id: string }>("POST", "/users", { username, password, display_name: `Mara ${run}` });
  await api.call("PUT", `/projects/${project.id}/members/${mara.id}`, { role: "member" });
  const id = `lanes-${run}`;
  const name = `Lanes ${run}`;
  const manifest = `id = "${id}"\nname = "${name}"\nversion = "1.0.0"\n\n[[views]]\nid = "lanes"\nname = "${name}"\nplace = "board"\n\n[permissions]\napi = ["tasks.read"]\n`;
  const pkg = packViews(manifest, { "index.html": "<!doctype html><p>Lanes</p>" });

  // Mara signs in: Settings has Plugins for her too.
  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });
  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);
  const hers = await context.newPage();
  await hers.goto("/settings");
  await hers.getByRole("link", { name: /Plugins/ }).click();
  const yours = hers.getByRole("region", { name: "Your plugins" });
  await expect(yours).toBeVisible();
  await expect(hers.getByRole("region", { name: "On this server" })).toBeVisible();
  await expect(hers.getByRole("region", { name: "Who manages plugins" })).toHaveCount(0);
  // Not a plugin manager, she still sees what is installed for everyone in the marketplace.
  await hers.goto("/marketplace/installed");
  const installedHere = hers.getByRole("list", { name: "Installed" });
  await expect(installedHere.getByRole("listitem").filter({ has: hers.getByRole("link", { name: "Knowledge", exact: true }) })).toContainText("Installed");
  await expect(hers.getByRole("navigation", { name: "Categories" }).getByRole("link", { name: /^Installed/ })).not.toContainText(/Installed\s*0$/);
  await hers.goto("/settings/plugins");

  // She adds it; what it asks is shown at once, and she turns it on.
  const chooser = hers.waitForEvent("filechooser");
  await yours.getByRole("button", { name: "Add a plugin for yourself" }).click();
  await (await chooser).setFiles({ name: "lanes.stithy", mimeType: "application/octet-stream", buffer: pkg });
  const allow = hers.getByRole("dialog", { name: `Turn on ${name} for yourself?` });
  await expect(allow).toContainText("It shows only to you and acts as you");
  await expect(allow.getByRole("checkbox", { name: /Read the project/ })).toBeChecked();
  await shot("team-own-plugin-allow", hers);
  await allow.getByRole("button", { name: "Turn on for me" }).click();
  await expect(allow).toBeHidden();
  const card = yours.getByRole("article", { name });
  await expect(card.getByText("● on")).toBeVisible();
  await shot("team-own-plugins", hers);
  expect(await hers.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

  // Her board offers it; the admin's doesn't.
  await hers.goto(`/p/${project.id}/board`);

  if (isPhone(hers)) await choose(hers.getByRole("combobox", { name: "Board view" }), `${name} · plugin`);
  else await hers.getByRole("group", { name: "Board view" }).getByRole("button", { name: new RegExp(name) }).click();
  await expect(hers.frameLocator(`iframe[title="${name}, a view of ${name}"]`).getByText("Lanes")).toBeVisible();
  await page.goto(`/p/${project.id}/board`);
  await expect(page.getByText(name)).toHaveCount(0);

  // The admin names her a plugin manager, and sees people's own plugins.
  await page.goto("/settings/plugins");
  const managers = page.getByRole("region", { name: "Who manages plugins" });
  await managers.getByRole("combobox", { name: "Add a person or group who manages plugins" }).selectOption({ label: `Mara ${run}` });
  await expect(managers.getByRole("button", { name: `Remove Mara ${run}` })).toBeVisible();
  const peoples = page.getByRole("region", { name: "People's own" });
  const row = peoples.locator("div", { hasText: name }).last();
  await expect(row).toContainText(`by Mara ${run} · on for 1 person`);
  // Its name and author read as a line, on a phone too (not a word per line beside what it asks).
  expect((await row.locator("span").first().boundingBox())?.width ?? 0).toBeGreaterThan(200);
  await shot("team-plugins-admin");

  // Turned off for everyone, it is gone from her board and says why.
  await row.getByRole("button", { name: "Turn off…" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Turn off" }).click();
  await expect(row.getByRole("button", { name: "Turn on again" })).toBeVisible();
  await hers.goto("/settings/plugins");
  await expect(hers.getByRole("article", { name }).getByText("turned off by a plugin manager")).toBeVisible();
  // As a manager now, she sees the plugins for everyone too.
  await expect(hers.getByRole("region", { name: "Who manages plugins" })).toBeVisible();
  // Her own is under Your plugins, not again under People's own.
  await expect(hers.getByRole("region", { name: "People's own" }).getByText(name)).toHaveCount(0);

  // Taken off the managers, and the plugin on again, for the other tests.
  await managers.getByRole("button", { name: `Remove Mara ${run}` }).click();
  await page.getByRole("dialog", { name: `Mara ${run} no longer manages plugins?` }).getByRole("button", { name: "Remove" }).click();
  await expect(managers.getByRole("button", { name: `Remove Mara ${run}` })).toHaveCount(0);
  await row.getByRole("button", { name: "Turn on again" }).click();
  await context.close();
});
