import type { Page } from "@playwright/test";

import { choose, expect, isPhone, tableView, test, turnView } from "./fixtures";

interface ProjectWorkflow {
  id: string;
  is_default: boolean;
  workflow: { name: string; initial: string; states: { id: string; name: string }[] };
}

interface Board {
  workflows: ProjectWorkflow[];
  tasks: { id: string; number: number; title: string; state: string; workflow_id: string | null }[];
}

// A card by its title link (phones show cards without the drag handle's marker).
const card = (page: Page, title: string) => turnView(page).getByRole("link", { name: title });

test("several workflows: a board each, a picker for new tasks, switching a task, deleting one", async ({
  page,
  project,
  api,
  shot,
}) => {
  // A second workflow from blocks, added in the editor.
  await page.goto(`/p/${project.id}/workflow`);
  // With one workflow there are no tabs: its name is in the field.
  await expect(page.getByRole("tablist", { name: "Workflows" })).toHaveCount(0);
  await page.getByRole("button", { name: "New workflow" }).click();
  const create = page.getByRole("dialog", { name: "New workflow" });
  await create.getByLabel("Name").fill("Bugs");
  await create.getByRole("checkbox", { name: "Plan", exact: true }).check();
  await create.getByRole("button", { name: "Add workflow" }).click();
  await expect(create).toBeHidden();
  const tabs = page.getByRole("tablist", { name: "Workflows" });
  await expect(tabs.getByRole("tab", { name: /Bugs/, selected: true })).toBeVisible();

  // Its name to change: in the toolbar, on a phone under "…".
  if (isPhone(page)) await page.getByRole("button", { name: "More options" }).click();
  await expect(page.locator("input[value='Bugs']").filter({ visible: true })).toBeVisible();

  if (isPhone(page)) await page.keyboard.press("Escape");

  // Names are unique within the project.
  await page.getByRole("button", { name: "New workflow" }).click();
  await create.getByLabel("Name").fill("bugs");
  await expect(create.getByText("already has a workflow by this name")).toBeVisible();
  await create.getByRole("button", { name: "Cancel" }).click();

  let board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  const bugs = board.workflows.find((w) => w.workflow.name === "Bugs")!;
  const main = board.workflows.find((w) => w.is_default)!;
  expect(board.workflows).toHaveLength(2);
  const mainStart = main.workflow.states.find((s) => s.id === main.workflow.initial)!.name;

  // The board shows all workflows at once; a menu narrows it to one.
  await page.goto(`/p/${project.id}/board`);
  const menu = page.getByRole("combobox", { name: "Workflows shown" });
  const showBoard = (name: RegExp) => choose(menu, name);
  await expect(menu).toContainText("All 2 workflows");

  // A new task goes to the workflow picked in New task.
  await page.getByRole("button", { name: "New task" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New task" });
  await dialog.getByLabel("Title").fill("Crash on start");
  await dialog.getByRole("radiogroup", { name: "Workflow" }).getByRole("radio", { name: /Bugs/ }).click();
  // The board shows every workflow: nothing to say about where it goes.
  await expect(dialog.getByText(/The task goes in/)).toHaveCount(0);
  await shot("new-task-workflow-picker");
  await dialog.getByRole("button", { name: "Create task" }).click();
  await expect(dialog).toBeHidden();
  await expect(turnView(page).getByRole("list", { name: "Up next" }).getByRole("listitem").filter({ hasText: "Crash on start" })).toContainText("Bugs");

  board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  const task = board.tasks.find((t) => t.title === "Crash on start")!;
  expect(task.workflow_id).toBe(bugs.id);
  expect(task.state).toBe(bugs.workflow.initial);

  // Each board shows only its own tasks.
  await showBoard(new RegExp(`^${main.workflow.name}`));
  await expect(card(page, "Crash on start")).toHaveCount(0);
  await showBoard(/^Bugs/);
  await expect(card(page, "Crash on start")).toBeVisible();
  await shot("board-workflow-switcher");

  // Narrowed to one, a task for another says where it goes, and the board shows all again.
  await showBoard(new RegExp(`^${main.workflow.name}`));
  await page.getByRole("button", { name: "New task" }).first().click();
  await dialog.getByLabel("Title").fill("Flaky login");
  await dialog.getByRole("radiogroup", { name: "Workflow" }).getByRole("radio", { name: /Bugs/ }).click();
  await expect(dialog).toContainText("The task goes in Bugs; the board then shows all workflows.");
  await dialog.getByRole("button", { name: "Create task" }).click();
  await expect(menu).toContainText("All 2 workflows");
  await expect(card(page, "Flaky login")).toBeVisible();
  await api.call("DELETE", `/tasks/${(await api.call<Board>("GET", `/projects/${project.id}/board`)).tasks.find((t) => t.title === "Flaky login")!.id}`);

  // The task switches to the default workflow, into its first column.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Task menu" }).click();
  await page.getByRole("menuitem", { name: "Switch workflow…" }).click();
  const switching = page.getByRole("dialog", { name: /to another workflow/ });
  await expect(switching.getByRole("radio", { name: new RegExp(main.workflow.name), checked: true })).toBeVisible();
  await expect(switching).toContainText(mainStart);
  await switching.getByRole("button", { name: "Switch" }).click();
  await expect(switching).toBeHidden();
  await expect.poll(async () => {
    const b = await api.call<Board>("GET", `/projects/${project.id}/board`);
    const t = b.tasks.find((x) => x.id === task.id)!;

    return [t.workflow_id, t.state];
  }).toEqual([main.id, main.workflow.initial]);

  // The timeline tells (on phones it's a tab of its own).
  if (!isPhone(page)) await expect(page.getByText(`Switched to the ${main.workflow.name} workflow`).first()).toBeVisible();

  // Back to Bugs, then delete it: its task switches to the workflow picked.
  await api.call("POST", `/tasks/${task.id}/workflow`, { workflow_id: bugs.id });
  await page.goto(`/p/${project.id}/workflow?workflow=${bugs.id}`);
  await page.getByRole("button", { name: "More options" }).click();
  await page.getByRole("dialog", { name: "More options" }).getByRole("button", { name: "Delete workflow…" }).click();
  const remove = page.getByRole("dialog", { name: "Delete Bugs?" });
  await expect(remove).toContainText("Its task switches to");
  await remove.getByRole("button", { name: "Delete workflow" }).click();
  await expect(remove).toBeHidden();
  await expect(page.getByRole("tablist", { name: "Workflows" })).toHaveCount(0);

  board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  expect(board.workflows).toHaveLength(1);
  expect(board.tasks.find((t) => t.id === task.id)!.workflow_id).toBe(main.id);
});

test("the default workflow can't be deleted, and another can become the default", async ({ page, project, api }) => {
  const board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  const main = board.workflows[0]!;

  const second = await api.call<ProjectWorkflow>("POST", `/projects/${project.id}/workflows`, {
    ...main.workflow,
    name: "Docs",
  });

  await page.goto(`/p/${project.id}/workflow`);
  await page.getByRole("button", { name: "More options" }).click();
  await expect(page.getByRole("dialog", { name: "More options" }).getByRole("button", { name: "Delete workflow…" })).toBeDisabled();
  await page.keyboard.press("Escape");

  await page.getByRole("tablist", { name: "Workflows" }).getByRole("tab", { name: /Docs/ }).click();
  await page.getByRole("button", { name: "More options" }).click();
  await page.getByRole("dialog", { name: "More options" }).getByRole("button", { name: "Make the default" }).click();
  await expect(page.getByRole("tab", { name: /Docs/ })).toContainText("default");

  const after = await api.call<Board>("GET", `/projects/${project.id}/board`);
  expect(after.workflows.find((w) => w.is_default)!.id).toBe(second.id);
  // A task created without a workflow goes to the new default.
  const task = await api.call<{ workflow_id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Write the guide" });
  expect(task.workflow_id).toBe(second.id);
});

test("import rules send items to a workflow", async ({ page, project, api }) => {
  const board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  await api.call("POST", `/projects/${project.id}/workflows`, { ...board.workflows[0]!.workflow, name: "Bugs" });

  await page.goto(`/p/${project.id}/settings`);
  await page.getByRole("button", { name: "Add a connection" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add a connection" });
  const rules = dialog.getByRole("group", { name: "Workflow for imported tasks" });
  await expect(rules).toContainText("Without a match, tasks go to");
  await rules.getByRole("button", { name: "Add rule" }).click();
  const rule = rules.getByRole("group", { name: "Rule 1" });
  await rule.getByLabel("Value").fill("Bug");
  await choose(rule.getByLabel("Workflow"), "→ Bugs");
  await rules.getByRole("button", { name: "Remove rule 1" }).click();
  await expect(rule).toHaveCount(0);
});

test("a second source for a repository that is imported already is warned about", async ({ page, project, api }) => {
  await api.call("POST", `/projects/${project.id}/imports`, {
    tracker: "github",
    name: "App issues",
    base_url: "https://api.github.com",
    token: "tok",
    query: "acme/app",
    options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
    target_state: null,
    import_labels: true,
    extra_labels: [],
    poll_minutes: 0,
    enabled: false,
  });

  await page.goto(`/p/${project.id}/settings`);
  await page.getByRole("button", { name: "Add a connection" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add a connection" });
  await dialog.getByRole("radio", { name: "GitHub" }).click();
  await dialog.getByLabel("Repository").fill("Acme/App");
  await expect(dialog.getByRole("status").filter({ hasText: "“App issues” imports from this repository already" })).toBeVisible();
  await dialog.getByLabel("Repository").fill("acme/other");
  await expect(dialog.getByText("imports from this repository already")).toHaveCount(0);
  // The buttons stay in view at the bottom of the long form.
  await expect(dialog.getByRole("button", { name: "Connect", exact: true })).toBeInViewport();
});

test("with several workflows, switching asks which one, and the bulk bar offers only the others", async ({ page, project, api }) => {
  const simple = await api.compose<{ name: string }>();
  await api.call("PUT", `/projects/${project.id}/workflow`, simple);
  await api.call("POST", `/projects/${project.id}/workflows`, { ...simple, name: "Bugs" });
  await api.call("POST", `/projects/${project.id}/workflows`, { ...simple, name: "Docs" });
  const a = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Tidy the README" });
  const b = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Fix the crash" });

  // Two to choose from: none is chosen for you.
  await page.goto(`/p/${project.id}/tasks/${a.id}`);
  await page.getByRole("button", { name: "Task menu" }).click();
  await page.getByRole("menuitem", { name: "Switch workflow…" }).click();
  const switching = page.getByRole("dialog", { name: /to another workflow/ });
  await expect(switching.getByRole("radio", { checked: true })).toHaveCount(0);
  await expect(switching.getByRole("button", { name: "Switch" })).toBeDisabled();
  await switching.getByRole("radio", { name: /Docs/ }).click();
  await expect(switching.getByRole("button", { name: "Switch" })).toBeEnabled();
  await switching.getByRole("button", { name: "Cancel" }).click();

  // Both follow the default: it isn't offered.
  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();
  const view = tableView(page);
  const table = view.getByRole("table");
  await table.getByLabel(`Select #${a.number}`).check();
  await table.getByLabel(`Select #${b.number}`).check();
  await view.getByRole("region", { name: "Selected tasks" }).getByRole("combobox", { name: "Send to workflow" }).click();
  await expect(view.getByRole("option")).toHaveText([/^Bugs/, /^Docs/]);
});

test("on a phone the editor's tools say what they add, and its menu stays above the tab bar", async ({ page, project, api }) => {
  test.skip(!isPhone(page), "phones only");
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.getByRole("button", { name: "Add column" }).getByText("Column", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Add block" }).getByText("Block", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "More options" }).click();
  const menu = page.getByRole("dialog", { name: "More options" });
  const box = (await menu.boundingBox())!;
  const bar = (await page.getByRole("link", { name: "Board", exact: true }).filter({ visible: true }).last().boundingBox())!;
  expect(box.y + box.height).toBeLessThanOrEqual(bar.y);
});
