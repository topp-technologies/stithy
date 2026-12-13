import type { FrameLocator, Page } from "@playwright/test";

import { expect, isPhone, test } from "./fixtures";
import type { Api } from "./fixtures";

// Budgets, the plugin that comes with Stithy: a limit per task and per
// month; at the limit, the agents pause (a hold the core keeps) until a
// task is allowed more or the limit is raised.

interface Session {
  id: string;
  state: string;
}

const frame = (page: Page, view: string): FrameLocator => page.frameLocator(`iframe[title="${view}, a view of Budgets"]`);

/** Sets the project's limits as its settings would. */
const limits = (api: Api, project: string, args: { month_usd: number | null; task_usd: number | null; pause: boolean }) =>
  api.call("POST", "/plugins/budgets/call", { project, view: "settings", name: "save", args });

test("a project's budget is set in its settings", async ({ page, project, shot }) => {
  await page.goto(`/p/${project.id}/settings#plugin-budgets-settings`);
  const form = frame(page, "Budget").getByRole("form", { name: "Budget" });
  await expect(form).toContainText("This month: $0.00");
  await form.getByLabel("Limit per month").fill("50");
  await form.getByLabel("Limit per task").fill("5");
  await form.getByRole("radio", { name: /Tell me and pause the agents/ }).check();
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form.getByRole("meter", { name: "This month's budget used" })).toBeVisible();
  await expect(form).toContainText("This month: $0.00 of $50.00");
  await shot("budget-settings");

  await page.reload();
  const again = frame(page, "Budget").getByRole("form", { name: "Budget" });
  await expect(again.getByLabel("Limit per month")).toHaveValue("50");
  await expect(again.getByLabel("Limit per task")).toHaveValue("5");
  await expect(again.getByRole("radio", { name: /Tell me and pause the agents/ })).toBeChecked();
});

test("a task pauses at its budget until allowed more", async ({ page, project, api, shot }) => {
  const harnesses = await api.call<{ harness: string; installed: boolean }[]>("GET", "/harnesses");
  test.skip(!harnesses.find((h) => h.harness === "pi")?.installed, "pi is not installed");
  await limits(api, project.id, { month_usd: null, task_usd: 1, pause: true });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Spend a lot" });

  // The priced fake model costs $1.22 a call: past the $1 limit at once.
  const started = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, {
    harness: "pi",
    model: "fake/fake-priced",
    prompt: "hello",
  });

  await expect.poll(async () => (await api.call<unknown[]>("GET", `/tasks/${task.id}/holds`)).length, { timeout: 30_000 }).toBe(1);
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state, { timeout: 15_000 }).toBe("exited");

  // The session says why it stopped, and that it goes on by itself.
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  await expect(page.getByRole("status").filter({ hasText: "Paused." })).toContainText("goes on by itself");
  await shot("session-budget-paused");

  // Above the task, on a phone too, without opening its details: allowed more in the plugin's dialog.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const paused = page.getByRole("alert").filter({ hasText: "reached its budget" });
  await expect(paused).toBeVisible();
  await expect(paused).toContainText("of $1.00");
  await shot("task-budget-paused");
  await paused.getByRole("button", { name: "Allow more" }).click();
  const allow = frame(page, "Allow more");
  await expect(allow.getByRole("alert")).toContainText("Paused: the budget is reached");
  await shot("task-budget-allow");
  await allow.getByRole("button", { name: "Allow $1.00 more" }).click();
  await expect(paused).toHaveCount(0);

  // Its part of the task's details: the task's own budget now (no tab of its own).
  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
  await expect(page.getByRole("tab", { name: "Budget" })).toHaveCount(0);
  const details = page.locator('iframe[title="Budget, a view of Budgets"]').locator("visible=true").contentFrame();
  await expect(details.getByText("This task's own budget")).toBeVisible();
  await expect(details.getByRole("alert")).toHaveCount(0);
  await expect(details.getByRole("button", { name: "Allow more…" })).toBeVisible();
  // The activity says why its agent stopped.
  const events = await api.call<{ message: string }[]>("GET", `/tasks/${task.id}/events`);
  expect(events.some((e) => e.message.includes("paused: #") && e.message.includes("reached its budget"))).toBe(true);
});

test("a task whose agent the project's monthly budget stopped says so above it", async ({ page, project, api }) => {
  const harnesses = await api.call<{ harness: string; installed: boolean }[]>("GET", "/harnesses");
  test.skip(!harnesses.find((h) => h.harness === "pi")?.installed, "pi is not installed");
  await limits(api, project.id, { month_usd: 1, task_usd: null, pause: true });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Spend the month" });

  // The priced fake model costs $1.22 a call: past the month's $1 at once.
  const started = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, { harness: "pi", model: "fake/fake-priced", prompt: "hello" });
  await expect.poll(async () => (await api.call<unknown[]>("GET", `/tasks/${task.id}/holds`)).length, { timeout: 30_000 }).toBe(1);
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state, { timeout: 15_000 }).toBe("exited");

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const paused = page.getByRole("alert").filter({ hasText: "this month's budget" });
  await expect(paused).toContainText("go on by themselves");
  await expect(paused.getByRole("button", { name: "Change the budget" })).toBeVisible();

  // Raised: it goes on, and the notice goes.
  await limits(api, project.id, { month_usd: null, task_usd: null, pause: true });
  await expect(paused).toHaveCount(0, { timeout: 30_000 });
  await api.call("POST", `/sessions/${started.id}/stop`).catch(() => undefined);
});
