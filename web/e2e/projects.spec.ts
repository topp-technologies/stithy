import { existsSync } from "node:fs";

import { e2eEnv } from "./env";
import { expect, test } from "./fixtures";
import { makeRepo } from "./repos";

test("add a project from the folder picker", async ({ page, shot }, info) => {
  const name = `added-${info.project.name}-${Date.now()}`;
  makeRepo(e2eEnv("PROJECTS"), name);

  await page.goto("/projects");
  await page.getByRole("button", { name: "Add project" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add project" });
  const row = dialog.locator("li", { hasText: name });
  await expect(row).toBeVisible();
  await shot("projects-add-dialog");
  await row.getByRole("button", { name: "Add", exact: true }).click();

  await expect(page).toHaveURL(/\/p\/[^/]+\/board$/);
  await expect(page.getByRole("link", { name: "Project settings" })).toBeVisible();

  await page.goto("/projects");
  await expect(page.getByRole("link", { name: new RegExp(`^${name}\\b`) }).first()).toBeVisible();
});

test("the logo on top leads to all projects", async ({ page, project, shot }) => {
  await page.goto(`/p/${project.id}/board`);
  await expect(page.getByRole("link", { name: "Project settings" })).toBeVisible();
  await shot("top-bar");
  await page.getByRole("link", { name: "All projects" }).click();
  await expect(page).toHaveURL(/\/projects$/);
});

test("removing a project takes its tasks and sessions, stopping its agents", async ({ page, project, api }) => {
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Some work" });
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const session = await api.call<{ id: string }>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    prompt: "hi",
  });

  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");
  // From the project's settings, at the bottom: the cards on Projects have no delete button.
  await page.goto("/projects");
  await expect(page.getByRole("button", { name: `Remove ${project.name}` })).toHaveCount(0);
  await page.goto(`/p/${project.id}/settings`);
  await page.getByRole("button", { name: "Remove project" }).click();
  const dialog = page.getByRole("dialog", { name: `Remove ${project.name} from Stithy?` });
  const goes = dialog.getByRole("list", { name: "Deleted with it" });
  await expect(goes).toContainText("its task");
  await expect(goes).toContainText("its session (the running agent is stopped first)");
  await expect(dialog).toContainText("on disk are kept");
  await dialog.getByRole("button", { name: "Remove project" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page).toHaveURL(/\/projects$/);
  await expect(page.getByText(project.path, { exact: true })).toHaveCount(0);
  expect(existsSync(project.path)).toBe(true);
});

test("a page that isn't there keeps the app around it and leads to the project's board", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/nothing-here`);
  await expect(page.getByRole("heading", { name: "Nothing here" })).toBeVisible();
  // The app's tabs are still there (on top, on a phone at the bottom).
  await expect(page.getByRole("navigation", { name: "Applications" }).getByRole("link", { name: "Board" })).toBeVisible();
  await page.getByRole("link", { name: `Go to the ${project.name} board` }).click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/board$`));
});

test("a project's card counts the tasks of all its workflows: backlog, in progress, done", async ({ page, project, api }) => {
  const board = await api.call<{ workflows: { workflow: object }[] }>("GET", `/projects/${project.id}/board`);
  const bugs = await api.call<{ id: string }>("POST", `/projects/${project.id}/workflows`, { ...board.workflows[0]!.workflow, name: "Bugs" });
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Crash on start", workflow_id: bugs.id });
  const doing = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Write the changelog" });
  await api.call("POST", `/tasks/${doing.id}/move`, { state: "review" });

  await page.goto("/projects");
  const card = page.getByRole("listitem").filter({ has: page.getByRole("link", { name: new RegExp(`^${project.name}\\b`) }) });
  await expect(card.getByRole("img", { name: "Backlog: 1, In progress: 1, Done: 0" })).toBeVisible();
  await expect(card).toContainText("2 tasks · ");
});
