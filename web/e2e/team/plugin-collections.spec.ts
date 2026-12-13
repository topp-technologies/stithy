import type { Browser, Page } from "@playwright/test";
import { e2eEnv } from "../env";
import { choose, expect, test } from "../fixtures";

// A collection for a group: what is released from it is in the marketplace
// of the people in the group (Mara), not of the others (Jun). Mara adds it
// for the group's people and turns it on for herself.

let added = 0;

async function signIn(browser: Browser, page: Page, username: string, password: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });

  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);

  return { page: await context.newPage(), close: () => context.close() };
}

test("a group's collection: its releases are offered to the group alone", async ({ page, browser, api, shot }) => {
  // Its own word in it: other specs name their people the same way, in the same worker.
  const run = `coll-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "a-long-password-1";
  const person = (n: string, shown: string) => api.call<{ id: string }>("POST", "/users", { username: `c${n}-${run}`, password, display_name: `${shown} ${run}` });
  const mara = await person("mara", "Mara");

  await person("jun", "Jun");
  const group = await api.call<{ id: string }>("POST", "/groups", { name: `Ops ${run}`, members: [mara.id] });
  const name = `Ops plugins ${run}`;
  const collection = await api.call<{ id: string }>("POST", "/plugin-collections", { name, group: group.id });
  const plugin = `On call ${run}`;
  const made = await api.call<{ id: string }>("POST", `/plugin-collections/${collection.id}/plugins`, { name: plugin });

  await api.call("POST", `/plugin-collections/${collection.id}/plugins/${made.id}/release`, { version: "1.0.0", notes: "Who is on call this week" });

  const maras = await signIn(browser, page, `cmara-${run}`, password);
  const juns = await signIn(browser, page, `cjun-${run}`, password);

  // Mara is in the group: the collection is hers to develop in, its plugin in the marketplace.
  await maras.page.goto("/marketplace/develop");
  await expect(maras.page.getByRole("listitem", { name })).toContainText(plugin);
  await maras.page.goto("/marketplace/all");
  await choose(maras.page.getByLabel("From"), name);
  const offered = maras.page.getByRole("list", { name: "All plugins" }).getByRole("listitem").filter({ hasText: plugin });
  await expect(offered).toContainText("1.0.0");
  await shot("team-collection-offered", maras.page);

  // She adds it for the group's people, then turns it on for herself.
  await offered.getByRole("button", { name: `Add for Ops ${run}` }).click();
  await expect(offered.getByRole("status")).toHaveText(`Added for Ops ${run}: each turns it on for themselves.`);
  await offered.getByRole("link", { name: "Turn on for me" }).click();
  await expect(maras.page).toHaveURL(/\/settings\/plugins$/);
  const hers = maras.page.getByRole("region", { name: "Shared with you" }).getByRole("article", { name: plugin });
  await expect(hers).toContainText(`with Ops ${run}`);
  await hers.getByRole("button", { name: "Turn on for me…" }).click();
  await maras.page.getByRole("dialog", { name: `Turn on ${plugin} for yourself?` }).getByRole("button", { name: "Turn on for me" }).click();
  await expect(hers.getByText("● on")).toBeVisible();
  // The marketplace says so.
  await maras.page.goto("/marketplace/all");
  await choose(maras.page.getByLabel("From"), name);
  await expect(offered.getByRole("link", { name: "On for you" })).toBeVisible();

  // Jun isn't: neither.
  await juns.page.goto("/marketplace/develop");
  await expect(juns.page.getByRole("heading", { name: "Development" })).toBeVisible();
  await expect(juns.page.getByRole("listitem", { name })).toHaveCount(0);
  const market: { catalogs: { id?: string; name: string }[]; offers: { catalog: string }[] } = await (await juns.page.request.get("/api/marketplace")).json();

  expect(market.catalogs.map((c) => c.name)).not.toContain(name);
  expect(market.offers.map((o) => o.catalog)).not.toContain(`collection-${collection.id}`);

  await maras.close();
  await juns.close();
});
