import type { Browser, Page } from "@playwright/test";
import { e2eEnv } from "../env";
import { choose, expect, isPhone, test } from "../fixtures";
import { packViews } from "../package";

// Sharing one's own plugin: Mara shares it with a group; Jun, in the
// group, turns it on for himself; an update asking for more asks him again;
// unshared, it is gone for him.

let added = 0;

async function signIn(browser: Browser, page: Page, username: string, password: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });

  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);

  return { page: await context.newPage(), close: () => context.close() };
}

test("a plugin shared with a group: turned on by another, updated, unshared", async ({ page, browser, project, api, shot }) => {
  // Its own word in it: other specs name their people the same way, in the same worker.
  const run = `shared-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "a-long-password-1";
  const people = await Promise.all(["mara", "jun"].map((n) => api.call<{ id: string }>("POST", "/users", { username: `s${n}-${run}`, password, display_name: `${n === "mara" ? "Mara" : "Jun"} ${run}` })));

  for (const p of people) await api.call("PUT", `/projects/${project.id}/members/${p.id}`, { role: "member" });
  const group = await api.call<{ id: string }>("POST", "/groups", { name: `Web ${run}`, members: people.map((p) => p.id) });
  const id = `rota-${run}`;
  const name = `Rota ${run}`;

  const pack = (version: string, api: string) =>
    packViews(`id = "${id}"\nname = "${name}"\nversion = "${version}"\n\n[[views]]\nid = "rota"\nname = "${name}"\nplace = "board"\n\n[permissions]\napi = [${api}]\n`, { "index.html": "<!doctype html><p>Rota</p>" });

  const mara = await signIn(browser, page, `smara-${run}`, password);
  const jun = await signIn(browser, page, `sjun-${run}`, password);

  // Mara adds it, turns it on, and shares it with her group.
  await mara.page.goto("/settings/plugins");
  const yours = mara.page.getByRole("region", { name: "Your plugins" });
  const chooser = mara.page.waitForEvent("filechooser");
  await yours.getByRole("button", { name: "Add a plugin for yourself" }).click();
  await (await chooser).setFiles({ name: "rota.stithy", mimeType: "application/octet-stream", buffer: pack("1.0.0", `"tasks.read"`) });
  await mara.page.getByRole("dialog", { name: `Turn on ${name} for yourself?` }).getByRole("button", { name: "Turn on for me" }).click();
  const card = yours.getByRole("article", { name });
  await expect(card).toContainText("only you");
  await card.getByRole("button", { name: "Share…" }).click();
  const share = mara.page.getByRole("dialog", { name: `Share ${name}` });
  await share.getByRole("radio", { name: new RegExp(`Web ${run}`) }).check();
  await shot("team-plugin-share", mara.page);
  await share.getByRole("button", { name: "Share", exact: true }).click();
  await expect(share).toBeHidden();
  await expect(card).toContainText(`shared with Web ${run} (1 person uses it)`);

  // Jun sees it under Shared with you and turns it on for himself.
  await jun.page.goto("/settings/plugins");
  const sharedWithJun = jun.page.getByRole("region", { name: "Shared with you" });
  const his = sharedWithJun.getByRole("article", { name });
  await expect(his).toContainText(`by Mara ${run} · with Web ${run}`);
  await expect(his).toContainText("Would read the project");
  await his.getByRole("button", { name: "Turn on for me…" }).click();
  await jun.page.getByRole("dialog", { name: `Turn on ${name} for yourself?` }).getByRole("button", { name: "Turn on for me" }).click();
  await expect(his.getByText("● on")).toBeVisible();
  await jun.page.goto(`/p/${project.id}/board`);

  if (isPhone(jun.page)) await choose(jun.page.getByRole("combobox", { name: "Board view" }), `${name} · plugin`);
  else await jun.page.getByRole("group", { name: "Board view" }).getByRole("button", { name: new RegExp(name) }).click();
  await expect(jun.page.frameLocator(`iframe[title="${name}, a view of ${name}"]`).getByText("Rota")).toBeVisible();

  // Mara uploads a newer version that asks for more: Jun is asked again.
  const update = mara.page.waitForEvent("filechooser");
  await yours.getByRole("button", { name: "Add a plugin for yourself" }).click();
  await (await update).setFiles({ name: "rota.stithy", mimeType: "application/octet-stream", buffer: pack("1.1.0", `"tasks.read", "people.read"`) });
  const hersAgain = mara.page.getByRole("dialog", { name: `What ${name} may do for you` });
  await expect(hersAgain.getByRole("checkbox", { name: /See people/ })).toBeChecked();
  await hersAgain.getByRole("button", { name: "Save" }).click();
  await expect(card).toContainText("1.1.0");
  await jun.page.goto("/settings/plugins");
  await expect(his).toContainText("An update asks for more: see people");
  await shot("team-plugins-shared", jun.page);
  expect(await jun.page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  await his.getByRole("button", { name: "Update…" }).click();
  const again = jun.page.getByRole("dialog", { name: `What ${name} may do for you` });
  await expect(again.getByRole("checkbox", { name: /See people/ })).toBeChecked();
  await again.getByRole("button", { name: "Save" }).click();
  await expect(his.getByRole("button", { name: "Update…" })).toHaveCount(0);

  // She stops sharing it: it is gone for him.
  await card.getByRole("button", { name: "Share…" }).click();
  await share.getByRole("button", { name: "Stop sharing" }).click();
  await expect(share).toBeHidden();
  await expect(card).toContainText("only you");
  await jun.page.reload();
  await expect(jun.page.getByRole("region", { name: "Shared with you" })).toHaveCount(0);

  await api.call("DELETE", `/groups/${group.id}`);
  await mara.close();
  await jun.close();
});
