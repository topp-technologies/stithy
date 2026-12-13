import { readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { expect, noWebgl, test, toolResult, type ToolArgs } from "./fixtures";

interface Session {
  id: string;
  state: string;
  role: string | null;
  plugin_id: string | null;
}

/** Calls one of Stithy's tools as the given agent (the fake Claude kept its token). */
async function assistantTool(page: Page, session: Session, name: string, args: ToolArgs) {
  const launch = JSON.parse(readFileSync(join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`), "utf8"));

  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${name}`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: args,
  });

  const out = await toolResult(res);

  expect(out.is_error, out.text).toBe(false);

  return out.text;
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(noWebgl);
});

// Marketplace → Development: a new plugin is named first, then developed with
// an agent; its sessions are listed on its page and open under it.
test("a new plugin gets a development session and lists it", async ({ page, api, project, shot }, info) => {
  const collection = `Dev ${info.project.name} ${process.pid}`;

  await page.goto("/marketplace/develop");
  await page.getByRole("button", { name: "New collection" }).click();
  const making = page.getByRole("dialog", { name: "New collection" });
  await making.getByLabel("Name").fill(collection);
  await making.getByRole("button", { name: "Make it" }).click();
  await expect(making).toBeHidden();

  const card = page.getByRole("listitem", { name: collection });
  await card.getByRole("button", { name: "New plugin" }).click();
  const naming = page.getByRole("dialog", { name: `New plugin in ${collection}` });
  await naming.getByLabel("Name").fill("Review queue");
  await naming.getByRole("button", { name: "Make it" }).click();

  // Its development page: not released, no session yet.
  await expect(page).toHaveURL(/\/marketplace\/develop\/[^/]+\/review-queue$/);
  await expect(page.getByRole("heading", { name: "Review queue" })).toBeVisible();
  await expect(page.getByText("not released yet")).toBeVisible();
  await expect(page.getByText("No session yet")).toBeVisible();

  await page.getByRole("button", { name: "New session" }).click();
  const start = page.getByRole("dialog", { name: "Develop Review queue" });
  // The fake agent writes the file it is told to, in the plugin's worktree.
  await start.getByLabel("What should it do? (optional)").fill("write review-queue/view/index.html <!doctype html><p>Waiting on a review</p>");
  await shot("plugin-dev-start");
  await start.getByRole("button", { name: "Start" }).click();

  await expect(page).toHaveURL(/\/marketplace\/develop\/[^/]+\/review-queue\/sessions\/[^/]+$/);
  const sessionId = page.url().split("/").pop()!;
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state).toBe("idle");
  const session = await api.call<Session>("GET", `/sessions/${sessionId}`);
  expect([session.role, session.plugin_id]).toEqual(["plugin-dev", "review-queue"]);
  await expect(page.getByText("Waiting on a review").first()).toBeVisible();

  // Back on the plugin's page, the session is listed; the collection shows the plugin as developed.
  await page.goto(page.url().replace(/\/sessions\/[^/]+$/, ""));
  const list = page.getByRole("list", { name: "Sessions of Review queue" });
  await expect(list.getByRole("link")).toHaveCount(1);
  await expect(list).toContainText("write review-queue");
  // What the agent wrote was committed after its turn, beside the plugin's start.
  await expect(page.getByText("2 changes of yours not released")).toBeVisible();

  // Released: its first version, from the manifest.
  await page.getByRole("button", { name: "Release…" }).click();
  const releasing = page.getByRole("dialog", { name: "Release Review queue" });
  await expect(releasing.getByLabel("Version")).toHaveValue("0.1.0");
  await releasing.getByLabel("What changed (optional)").fill("Shows what waits on a review");
  await shot("plugin-dev-release");
  await releasing.getByRole("button", { name: "Release 0.1.0" }).click();
  const released = page.getByRole("dialog", { name: "Review queue 0.1.0 is released" });
  await expect(released).toContainText("review-queue/v0.1.0");
  await released.getByRole("button", { name: "Done" }).click();
  await expect(page.getByText("released 0.1.0")).toBeVisible();
  await expect(page.getByText("all of yours released")).toBeVisible();
  await shot("plugin-dev-page");
  await list.getByRole("link").click();
  await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));

  // Its page shows in projects, to its developer, as the working copy; a change reloads it.
  await page.goto(`/p/${project.id}/views/review-queue/main`);
  await expect(page.getByText("Development version")).toBeVisible();
  const frame = page.frameLocator('iframe[title="Review queue, a view of Review queue"]');
  await expect(frame.getByText("Waiting on a review")).toBeVisible();
  await shot("plugin-dev-live");
  await api.call("POST", `/sessions/${sessionId}/prompt`, { text: "write review-queue/view/index.html <!doctype html><p>Nothing waits</p>", submit: true });
  await expect(frame.getByText("Nothing waits")).toBeVisible();

  // Stopped: released, but not installed here, so it shows nowhere.
  await page.getByRole("button", { name: "Stop developing" }).click();
  await expect(page.getByText("Development version")).toHaveCount(0);

  await page.goto("/marketplace/develop");
  await expect(card.getByRole("list", { name: `Plugins in ${collection}` })).toContainText("developing");
  // Sessions of a collection aren't any project's.
  await page.goto("/projects");
  await expect(page.getByText(collection)).toHaveCount(0);
});

// Asked for a plugin, the board assistant starts a development session of
// it in the person's collection; the person follows it on the plugin's page.
test("the assistant has a plugin built in a development session", async ({ page, api, project }, info) => {
  const collection = `Assisted ${info.project.name} ${process.pid}`;
  await api.call("POST", "/plugin-collections", { name: collection, only_me: true });

  await page.goto(`/p/${project.id}/board`);
  await page.getByTitle("Ask the board assistant").filter({ visible: true }).click();
  await page.getByLabel("Message to the assistant").fill("Can I see the tasks as a graph?");
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("as a graph");
  let session: Session | null = null;

  await expect.poll(async () => (session = (await api.call<{ session: Session | null }>("GET", `/projects/${project.id}/assistant`)).session)).toBeTruthy();

  const said = await assistantTool(page, session!, "develop_plugin", { collection, new_name: "Task graph", request: "The tasks as a graph of their links.", harness: "demo" });
  const link = /\/marketplace\/develop\/[^ ]+\/sessions\/[^ ;)]+/.exec(said)?.[0];
  expect(link, said).toBeTruthy();

  await page.goto(link!.replace(/\/sessions\/.*/, ""));
  await expect(page.getByRole("heading", { name: "Task graph" })).toBeVisible();
  await expect(page.getByText("not released yet")).toBeVisible();
  await expect(page.getByRole("list", { name: "Sessions of Task graph" }).getByRole("listitem")).toHaveCount(1);
});
