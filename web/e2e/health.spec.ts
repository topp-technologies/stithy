import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { FrameLocator, Page } from "@playwright/test";

import { expect, isPhone, test, toolResult, type ToolArgs } from "./fixtures";

interface Session {
  id: string;
  title: string | null;
  task_id: string | null;
}

interface Workflow {
  name: string;
  free_moves: boolean;
}

// Workflow health, the plugin that comes with Stithy: its Health panel in
// the workflow editor, its review by an agent of its own, and its page
// across the projects.

const panel = (page: Page): FrameLocator => page.frameLocator('iframe[title="Health, a view of Workflow health"]');
const across = (page: Page): FrameLocator => page.frameLocator('iframe[title="Workflow health, a view of Workflow health"]');
const launchOf = (session: Session) => join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);

/** Opens the Health panel: its button in the editor's bar, on a phone in "…". */
async function openHealth(page: Page) {
  if (isPhone(page)) {
    await page.getByRole("button", { name: "More options" }).click();
    await page.getByRole("dialog", { name: "More options" }).getByRole("button", { name: "Health" }).click();

    return;
  }

  await page.getByRole("button", { name: /^Health/ }).click();
}

/** Calls one of the agent's tools as it (the fake Claude kept its token). */
async function tool(page: Page, session: Session, name: string, args: ToolArgs) {
  const launch = JSON.parse(readFileSync(launchOf(session), "utf8"));

  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${name}`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: args,
  });

  const out = await toolResult(res);
  expect(out.is_error, out.text).toBe(false);

  return out.text;
}

test("the Health panel shows where tasks were held up, and its agent proposes a change", async ({ page, project, api, shot }) => {
  const simple = await api.compose<Workflow>();
  await api.call("PUT", `/projects/${project.id}/workflow`, simple);
  const task = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Add login" });
  const move = (state: string) => api.call("POST", `/tasks/${task.id}/move`, { state });
  // Moved on and back by a person, then done: friction.
  await move("review");
  await move("in_progress");
  await move("done");

  await page.goto(`/p/${project.id}/workflow`);
  // Its badge: the columns that held tasks up.

  if (!isPhone(page)) await expect(page.getByRole("button", { name: /^Health/ })).toContainText("3");

  await openHealth(page);
  const health = panel(page);
  const places = health.getByRole("list", { name: "Friction by column" });
  await expect(places).toContainText("In progress");
  await expect(places).toContainText("1× sent back by a person");
  // One stay is "once", not "usually".
  await expect(places).toContainText("once, under a minute");
  await shot("workflow-health");

  // A review: an agent of its own gets what was recorded.
  await health.getByRole("button", { name: "Review this workflow" }).click();
  await expect(health.getByRole("status")).toContainText("is reviewing it");
  const sessions = await api.call<{ sessions: Session[] }>("GET", `/projects/${project.id}/sessions`);
  const reviewer = sessions.sessions.find((s) => s.title?.startsWith("Review of"))!;
  expect(reviewer.task_id).toBeNull();
  // As a chat its prompt comes after its start.
  await expect.poll(() => existsSync(launchOf(reviewer)) && readFileSync(launchOf(reviewer), "utf8").includes("Add login")).toBe(true);
  const launch = readFileSync(launchOf(reviewer), "utf8");
  expect(launch).toContain("Review the workflow");
  expect(launch).toContain("sent back by a person");
  expect(launch).toContain("Add login");

  // It looks closer and proposes, through the plugin's tools.
  expect(await tool(page, reviewer, "workflow_health_friction", { task: task.number })).toContain("from Review back to In progress");
  await tool(page, reviewer, "workflow_health_propose", {
    workflow: { ...simple, free_moves: false },
    summary: "Move tasks with buttons, not by hand.",
    changes: [{ what: "Tasks move only with buttons", why: "#1 was moved back and forth", tasks: [task.number] }],
  });

  // The editor shows it, by the plugin's agent; a reply goes to that agent. (On a phone the panel covers the editor: closed first.)
  if (isPhone(page)) await page.getByRole("button", { name: "Close Health" }).click();

  const card = page.getByRole("region", { name: "Proposed workflow change" });
  await expect(card).toContainText("By an agent of Workflow health, for you to apply");
  await expect(card.getByRole("list", { name: "Changes" })).toContainText("#1 was moved back and forth");
  await shot("workflow-health-proposal");
  await card.getByRole("button", { name: "Reply" }).click();
  await card.getByLabel("Your answer to the proposal").fill("Keep drags for Backlog");
  await card.getByRole("button", { name: "Send" }).click();
  await expect(card.getByLabel("Your answer to the proposal")).toBeHidden();
  await card.getByRole("button", { name: "Apply" }).click();
  await expect(card).toBeHidden();
  expect((await api.call<{ free_moves: boolean }>("GET", `/projects/${project.id}/workflow`)).free_moves).toBe(false);
});

test("each workflow has its own health, and the page across projects opens it", async ({ page, project, api, shot }) => {
  const simple = await api.compose<Workflow>();
  await api.call("PUT", `/projects/${project.id}/workflow`, simple);
  const bugs = await api.call<{ id: string }>("POST", `/projects/${project.id}/workflows`, { ...simple, name: "Bugs" });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Crash", workflow_id: bugs.id });
  await api.call("POST", `/tasks/${task.id}/move`, { state: "review" });
  await api.call("POST", `/tasks/${task.id}/move`, { state: "in_progress" });

  // In Settings, as the plugin's page outside projects.
  await page.goto("/settings");
  await page.getByRole("link", { name: /Workflow health/ }).first().click();
  const card = across(page).getByRole("article", { name: project.name });
  await expect(card.getByRole("button", { name: /^Bugs/ })).toContainText("1× sent back by a person");
  // The other workflow held nothing up: not listed.
  await expect(card.getByRole("button", { name: new RegExp(`^${simple.name}`) })).toHaveCount(0);
  await shot("workflow-health-across");

  // A workflow opens in the editor, its Health beside the canvas.
  await card.getByRole("button", { name: /^Bugs/ }).click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/workflow\\?.*workflow=${bugs.id}`));
  await expect(panel(page).getByRole("list", { name: "Friction by column" })).toContainText("1× sent back by a person");
  // On a phone it covers the page; closed, the editor is back.
  await page.getByRole("button", { name: "Close Health" }).click();
  await expect(page.getByRole("complementary", { name: "Health" })).toHaveCount(0);

  // The default workflow's own health: nothing held up.
  await page.goto(`/p/${project.id}/workflow`);
  await openHealth(page);
  await expect(panel(page).getByText("Nothing held its tasks up in this time.")).toBeVisible();

  if (!isPhone(page)) await expect(page.getByRole("complementary", { name: "Health" })).toBeVisible();
});
