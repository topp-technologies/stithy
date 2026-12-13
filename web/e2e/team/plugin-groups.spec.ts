import type { Browser, Page } from "@playwright/test";
import { e2eEnv } from "../env";
import { choose, expect, isPhone, test } from "../fixtures";
import { packViews } from "../package";

// A plugin for everyone, used only by a group: the admin installs it
// and limits it to Web; Mara, in Web, sees its view; Jun doesn't.

let added = 0;

async function boardOf(browser: Browser, page: Page, username: string, password: string, project: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });

  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);
  const p = await context.newPage();

  await p.goto(`/p/${project}/board`);

  return { page: p, close: () => context.close() };
}

test("a plugin for everyone used only by a group", async ({ page, browser, project, api, shot }) => {
  // Its own word in it: other specs name their people the same way, in the same worker.
  const run = `groups-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "a-long-password-1";
  const mara = await api.call<{ id: string }>("POST", "/users", { username: `gmara-${run}`, password });
  const jun = await api.call<{ id: string }>("POST", "/users", { username: `gjun-${run}`, password });

  for (const p of [mara, jun]) await api.call("PUT", `/projects/${project.id}/members/${p.id}`, { role: "member" });
  const group = await api.call<{ id: string }>("POST", "/groups", { name: `Web ${run}`, members: [mara.id] });
  const id = `deploys-${run}`;
  const name = `Deploys ${run}`;
  const manifest = `id = "${id}"\nname = "${name}"\nversion = "1.0.0"\n\n[[views]]\nid = "deploys"\nname = "${name}"\nplace = "board"\n\n[permissions]\napi = ["tasks.read"]\n`;

  // The admin installs it for everyone, then limits it to Web.
  await page.goto("/marketplace/all");
  await page.getByLabel("Plugin package").setInputFiles({ name: "deploys.stithy", mimeType: "application/octet-stream", buffer: packViews(manifest, { "index.html": "<!doctype html><p>Deploys</p>" }) });
  await page.getByRole("dialog", { name: `Allow ${name}?` }).getByRole("button", { name: "Allow and turn on" }).click();
  const row = page.getByRole("region", { name: "What it may do" });
  await row.getByRole("button", { name: "Used by everyone" }).click();
  const who = page.getByRole("dialog", { name: `Who uses ${name}` });
  await who.getByRole("radio", { name: "Only the members of these groups" }).check();
  await who.getByRole("checkbox", { name: `Web ${run}` }).check();
  await shot("team-plugin-used-by");
  await who.getByRole("button", { name: "Save" }).click();
  await expect(who).toBeHidden();
  await expect(row.getByRole("button", { name: `Used by Web ${run}` })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

  // Mara, in Web, has it on her board; Jun doesn't.
  const hers = await boardOf(browser, page, `gmara-${run}`, password, project.id);

  if (isPhone(hers.page)) await choose(hers.page.getByRole("combobox", { name: "Board view" }), `${name} · plugin`);
  else await hers.page.getByRole("group", { name: "Board view" }).getByRole("button", { name: new RegExp(name) }).click();
  await expect(hers.page.frameLocator(`iframe[title="${name}, a view of ${name}"]`).getByText("Deploys")).toBeVisible();
  const his = await boardOf(browser, page, `gjun-${run}`, password, project.id);
  await expect(his.page.getByRole("heading", { name: /board/i }).or(his.page.getByRole("main")).first()).toBeVisible();
  await expect(his.page.getByText(name)).toHaveCount(0);

  await hers.close();
  await his.close();
  await api.call("DELETE", `/plugins/${id}`);
  await api.call("DELETE", `/groups/${group.id}`);
});
