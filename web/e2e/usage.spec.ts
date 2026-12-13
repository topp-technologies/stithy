import type { FrameLocator, Page } from "@playwright/test";

import { expect, isPhone, test } from "./fixtures";

// Usage, the plugin of views that comes with Stithy: what agents used and
// cost, on a task's tab, on a project's page and across the projects.

interface Session {
  id: string;
  state: string;
}

const frame = (page: Page, view: string): FrameLocator => page.frameLocator(`iframe[title="${view}, a view of Usage"]`);

test("a task's usage on its tab, the project's page by column, task and model, and across projects", async ({ page, project, api, shot }) => {
  const harnesses = await api.call<{ harness: string; installed: boolean }[]>("GET", "/harnesses");
  test.skip(!harnesses.find((h) => h.harness === "pi")?.installed, "pi is not installed");
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Count tokens" });
  // The priced fake model costs $1.22 a call.
  const started = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, { harness: "pi", model: "fake/fake-priced", prompt: "hello" });
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state, { timeout: 30_000 }).toBe("idle");
  await expect
    .poll(async () => (await api.call<{ total: { cost_usd: number } }>("GET", `/tasks/${task.id}/usage`)).total.cost_usd, { timeout: 15_000 })
    .toBeGreaterThan(0);

  // The task's tab: by step (Backlog, where the task was) and by agent.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("tab", { name: "Usage" }).click();
  const tab = frame(page, "Usage");
  await expect(tab.getByText(/^Its agents used \$\d+\.\d\d/)).toBeVisible();
  await expect(tab.getByRole("region", { name: "By step" })).toContainText("Backlog");
  await expect(tab.getByRole("region", { name: "By agent" })).toContainText("#1");
  await shot("task-usage");

  // The project's page, from the top bar on a wide screen.
  if (isPhone(page)) await page.goto(`/p/${project.id}/views/usage/project`);
  else await page.getByRole("link", { name: "Usage", exact: true }).click();

  const usage = frame(page, "Usage");
  await expect(usage.getByText(/^Agents used \$\d+\.\d\d/)).toBeVisible();
  await expect(usage.getByRole("figure", { name: "Spend per day" })).toBeVisible();
  await expect(usage.getByRole("region", { name: "By column" })).toContainText("Backlog");
  await expect(usage.getByRole("region", { name: "By task" })).toContainText("#1 Count tokens");
  await expect(usage.getByRole("region", { name: "By model" })).toContainText("fake-priced");
  await expect(usage.getByRole("region", { name: "By label" })).toContainText("No label");
  await shot("project-usage");
  // A task opens from it.
  await usage.getByRole("region", { name: "By task" }).getByRole("button", { name: "#1 Count tokens" }).click();
  await expect(page).toHaveURL(new RegExp(`/tasks/${task.id}`));

  // Across the projects: this one, with what it spent; it opens its page.
  await page.goto("/apps/usage/across");
  const across = frame(page, "Usage");
  const row = across.getByRole("region", { name: "By project" }).getByRole("button", { name: project.name });
  await expect(row).toBeVisible();
  await row.click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/views/usage/project`));
});
