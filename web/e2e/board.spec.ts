import type { Page } from "@playwright/test";

import { expect, isPhone, tableView, test, turnView } from "./fixtures";

interface Task {
  id: string;
  number: number;
  title: string;
  state: string;
  labels: string[];
  position: number;
}

interface Session {
  id: string;
  state: string;
}

async function createTask(page: Page, title: string, labels: string[]) {
  await page.getByRole("button", { name: "New task" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New task" });
  await dialog.getByLabel("Title").fill(title);
  const labelInput = dialog.locator("#task-labels");

  for (const label of labels) {
    await labelInput.fill(label);
    await labelInput.press("Enter");
  }

  await dialog.getByRole("button", { name: "Create task" }).click();
  await expect(dialog).toBeHidden();
}

test("create a task: it is up next; moved on by hand on its page, it is your turn, with its labels and links", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/board`);
  await createTask(page, "Fix the greeting", ["bug", "area::cli"]);

  const next = turnView(page).getByRole("list", { name: "Up next" });
  await expect(next.getByRole("listitem").filter({ hasText: "Fix the greeting" })).toBeVisible();
  await shot("board-task-created");

  // Moving by hand happens on the task page: its state badge is a picker (the workflow allows it).
  await next.getByRole("link", { name: /Fix the greeting/ }).click();
  await page.getByRole("combobox", { name: "State" }).click();
  const menu = page.getByRole("listbox", { name: "Move to" });
  await expect(menu.getByRole("option", { selected: true })).toHaveText("Backlog");
  await shot("task-state-picker");
  await menu.getByRole("option", { name: "Review" }).click();
  await expect(page.getByRole("combobox", { name: "State" })).toHaveText("Review");
  await page.getByRole("button", { name: "Back", exact: true }).first().click();

  const card = turnView(page).getByRole("list", { name: "Your turn" }).getByRole("listitem").filter({ hasText: "Fix the greeting" });
  await expect(card).toContainText("Moved on by hand: Done is next.");
  // Its labels and links (tickets, pull requests, pages) show on the card.
  await expect(card.getByText("bug", { exact: true })).toBeVisible();
  const task = (await api.call<{ tasks: Task[] }>("GET", `/projects/${project.id}/board`)).tasks.find((t) => t.title === "Fix the greeting")!;

  await api.call("POST", `/tasks/${task.id}/links`, { url: "https://example.com/specs/greeting", kind: "ticket" });
  await expect(card.getByRole("list", { name: "Links" }).getByRole("listitem")).toHaveCount(1);
  await expect(next.getByText("Fix the greeting")).toHaveCount(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
});

test("an agent at work is under Agents working; one that failed is stuck; go through what waits one at a time", async ({ page, project, api, shot }) => {
  const turn = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Check the wording" });
  await api.call("POST", `/tasks/${turn.id}/move`, { state: "review" });

  const busy = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Long build" });
  await api.call("POST", `/tasks/${busy.id}/move`, { state: "in_progress" });
  await api.call("POST", `/tasks/${busy.id}/sessions`, { harness: "claude", prompt: "work Bash sleep 600" });

  // An agent that dies in the task's column, and nothing moved the task since.
  const broken = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Broken migration" });
  await api.call("POST", `/tasks/${broken.id}/move`, { state: "review" });
  const agent = await api.call<Session>("POST", `/tasks/${broken.id}/sessions`, { harness: "claude", prompt: "hello" });
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${agent.id}`)).state).toBe("idle");
  await api.call("POST", `/sessions/${agent.id}/prompt`, { text: "crash" });

  await page.goto(`/p/${project.id}/board`);
  const view = turnView(page);
  await expect(view.getByRole("list", { name: "Agents working" })).toContainText("Long build");
  const stuck = view.getByRole("list", { name: "Stuck" }).getByRole("listitem").filter({ hasText: "Broken migration" });
  await expect(stuck).toContainText("The agent failed (exit 3)", { timeout: 30_000 });
  await expect(view.getByRole("list", { name: "Your turn" })).toContainText("Check the wording");
  await shot("board-whose-turn-stuck");

  // One at a time: what waits for you, then the stuck one with a turn, then nothing.
  await view.getByRole("button", { name: "Go through them" }).click();
  const focus = view.getByRole("dialog", { name: "Your turn, one at a time" });
  await expect(focus).toContainText("1 of 2");
  await expect(focus.getByRole("heading", { name: "Check the wording" })).toBeVisible();
  await shot("board-focus-queue");
  await focus.getByRole("button", { name: "Later" }).click();
  await expect(focus).toContainText("2 of 2");
  await expect(focus.getByRole("heading", { name: "Broken migration" })).toBeVisible();
  await expect(focus).toContainText("The agent failed (exit 3)");
  await focus.getByRole("button", { name: "Later" }).click();
  // Both put off: they still wait, and the end says so.
  await expect(focus).toContainText("You went through all of them");
  await expect(focus).toContainText("2 put off for later still wait for you.");
  await expect(focus).toContainText("1 agent is working.");
  await focus.getByRole("button", { name: "Back to the board" }).click();
  await expect(focus).toBeHidden();
});

test("back from a task, the board shows the workflows it showed before", async ({ page, project, api }) => {
  const board = await api.call<{ workflows: { workflow: object }[] }>("GET", `/projects/${project.id}/board`);
  const bugs = await api.call<{ id: string }>("POST", `/projects/${project.id}/workflows`, { ...board.workflows[0]!.workflow, name: "Bugs" });
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Crash on start", workflow_id: bugs.id });

  await page.goto(`/p/${project.id}/board`);
  const shown = page.getByRole("combobox", { name: "Workflows shown" });
  await expect(shown).toHaveText(/All 2 workflows/);
  await turnView(page).getByRole("list", { name: "Up next" }).getByRole("link", { name: /Crash on start/ }).click();
  await expect(page.getByRole("heading", { name: /Crash on start/ })).toBeVisible();
  await page.getByRole("button", { name: "Back", exact: true }).first().click();
  // Not narrowed to the task's workflow.
  await expect(shown).toHaveText(/All 2 workflows/);
  await expect(page).not.toHaveURL(/workflow=/);

  // The search and the label stay too, whichever way back.
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Write the changelog", labels: ["docs"] });
  const search = page.getByRole("textbox", { name: "Search tasks" });
  await search.fill("Crash");
  await turnView(page).getByRole("list", { name: "Up next" }).getByRole("link", { name: /Crash on start/ }).click();
  await expect(page.getByRole("heading", { name: /Crash on start/ })).toBeVisible();
  await page.goBack();
  await expect(search).toHaveValue("Crash");
  await search.fill("");
  await page.getByRole("combobox", { name: "Label" }).click();
  await page.getByRole("option", { name: "docs" }).click();
  await turnView(page).getByRole("list", { name: "Up next" }).getByRole("link", { name: /Write the changelog/ }).click();
  await page.getByRole("button", { name: "Back", exact: true }).first().click();
  await expect(page.getByRole("combobox", { name: "Label" })).toHaveText(/Label: docs/);
  await expect(turnView(page).getByRole("list", { name: "Up next" })).not.toContainText("Crash on start");
  // A kept filter says what it leaves out, and clears in a click.
  const narrowed = page.getByRole("note").filter({ hasText: "Showing only tasks labelled docs." });
  await expect(narrowed).toBeVisible();
  await narrowed.getByRole("button", { name: "Show all" }).click();
  await expect(turnView(page).getByRole("list", { name: "Up next" })).toContainText("Crash on start");
  await expect(narrowed).toBeHidden();
});

test("each workflow's tag has its own colour, unlike the column's pill", async ({ page, project, api, shot }) => {
  const board = await api.call<{ workflows: { workflow: object }[] }>("GET", `/projects/${project.id}/board`);
  const bugs = await api.call<{ id: string }>("POST", `/projects/${project.id}/workflows`, { ...board.workflows[0]!.workflow, name: "Bugs" });
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Crash on start", workflow_id: bugs.id });
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Write the changelog" });

  await page.goto(`/p/${project.id}/board`);
  const next = turnView(page).getByRole("list", { name: "Up next" });
  const tag = (title: string) => next.getByRole("listitem").filter({ hasText: title }).locator("[data-workflow]");
  await expect(tag("Crash on start")).toHaveText("Bugs");
  const colour = (title: string) => tag(title).evaluate((e) => getComputedStyle(e).color);
  expect(await colour("Crash on start")).not.toBe(await colour("Write the changelog"));
  // Square with the workflow icon: labels are round, so a workflow "Bugs" and a label "bugs" differ.
  expect(await tag("Crash on start").evaluate((e) => getComputedStyle(e).borderRadius)).toBe("4px");
  await expect(tag("Crash on start").locator("svg")).toHaveCount(1);
  await shot("board-workflow-tags");

  // The filter's options carry the same colours, and the chosen one colours the filter.
  const filter = page.getByRole("combobox", { name: "Workflows shown" });
  await filter.click();
  const option = page.getByRole("option", { name: "Bugs" });
  const dot = await option.locator("span[aria-hidden=true]").first().evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(dot).toBe(await colour("Crash on start"));
  await option.click();
  await expect(filter).toHaveText(/Bugs/);
  expect(await filter.evaluate((e) => getComputedStyle(e).color)).toBe(await colour("Crash on start"));
});

test("the table: every task by whose turn, searched, and several changed at once", async ({ page, project, api, shot }) => {
  const make = async (title: string, labels: string[], state?: string) => {
    const t = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title, labels });

    if (state) await api.call("POST", `/tasks/${t.id}/move`, { state });

    return t;
  };

  const a = await make("Parse the config", ["config"]);
  const b = await make("Print the version", []);
  await make("Answer the issue", [], "review");
  await make("Old work", [], "done");

  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();
  const view = tableView(page);
  const table = view.getByRole("table", { name: "Tasks" });
  await expect(table.getByRole("rowgroup", { name: "Your turn" })).toContainText("Answer the issue");
  await expect(table.getByRole("rowgroup", { name: "Backlog" })).toContainText("Parse the config");
  // Done stays out until asked for.
  await expect(table).not.toContainText("Old work");
  await view.getByRole("button", { name: "Show the 1 done" }).click();
  await expect(table.getByRole("rowgroup", { name: "Done" })).toContainText("Old work");
  await shot("board-table");

  // The progress says which column the task is in; hovering a step names it (a phone has no hover).
  const progress = table.getByRole("row").filter({ hasText: "Answer the issue" }).getByRole("img", { name: /^Column \d+ of \d+: / });
  await expect(progress).toHaveAccessibleName(/: Review$/);

  if (!isPhone(page)) {
    const first = progress.locator("[data-step]").first();
    const name = (await first.getAttribute("data-step"))!;
    await expect(first.getByText(name, { exact: true })).toBeHidden();
    await first.hover();
    await expect(first.getByText(name, { exact: true })).toBeVisible();
    await shot("board-table-step");
    await page.mouse.move(0, 0);
  }

  await page.getByLabel("Search tasks").fill("print");
  // The heading's row, the group's and the task's.
  await expect(table.getByRole("row")).toHaveCount(3);
  // The board's filters are the same in both views: whose turn, searched.
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Whose turn" }).click();
  await expect(turnView(page).getByText("Parse the config").filter({ visible: true })).toHaveCount(0);
  await page.getByLabel("Search tasks").fill("");
  await expect(turnView(page).getByText("Parse the config").filter({ visible: true }).first()).toBeVisible();
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();

  // Two selected: a label for both, then both to Review.
  await table.getByLabel(`Select #${a.number}`).check();
  await table.getByLabel(`Select #${b.number}`).check();
  const tableTop = (await table.boundingBox())!.y;
  const bulk = view.getByRole("region", { name: "Selected tasks" });
  await expect(bulk).toContainText("2 selected");
  // It floats at the foot: the table stays where it was.
  expect((await table.boundingBox())!.y).toBe(tableTop);
  await bulk.getByRole("button", { name: "Labels…" }).click();
  const dialog = view.getByRole("dialog", { name: "Add a label to 2 tasks" });
  await dialog.getByLabel("Label").fill("urgent");
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${b.id}`)).labels).toEqual(["urgent"]);
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${a.id}`)).labels).toEqual(["config", "urgent"]);

  await table.getByLabel(`Select #${a.number}`).check();
  await table.getByLabel(`Select #${b.number}`).check();
  await bulk.getByRole("combobox", { name: "Move to" }).click();
  // A menu of where to go: no column is marked as chosen.
  await expect(view.getByRole("option", { selected: true })).toHaveCount(0);
  await view.getByRole("option", { name: "Review" }).click();
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${a.id}`)).state).toBe("review");
  await expect(table.getByRole("rowgroup", { name: "Your turn" })).toContainText("Print the version");

  // Grouped by column: one workflow's pipeline.
  await view.getByRole("combobox", { name: "Group by" }).click();
  await view.getByRole("option", { name: "Column" }).click();
  await expect(table.getByRole("rowgroup", { name: /· Review$/ })).toContainText("Parse the config");

  // Remembered.
  await page.reload();
  await expect(page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" })).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
});

test("a long title stays inside its card", async ({ page, project, api, shot }) => {
  const long = `Fix ${"src/components/very/deeply/nested/path/".repeat(4)}Widget.tsx crashing when the list is empty and the user scrolls back up quickly`;
  const t = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: long });
  await api.call("POST", `/tasks/${t.id}/move`, { state: "review" });
  await page.goto(`/p/${project.id}/board`);
  const card = turnView(page).getByRole("list", { name: "Your turn" }).getByRole("listitem").filter({ hasText: "Widget.tsx" });
  await expect(card).toBeVisible();

  // The title stays inside the card, and the card inside the screen.
  const over = await card.evaluate((el) => {
    const box = el.getBoundingClientRect();

    return box.right > innerWidth + 1 || [...el.querySelectorAll("*")].some((c) => c.getBoundingClientRect().right > box.right + 1);
  });

  expect(over).toBe(false);
  await shot("board-long-title");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
});

test("on a phone the board's top is two short rows, and the assistant is in the top bar", async ({ page, project, api }) => {
  test.skip(!isPhone(page), "phones only");
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Check the wording", labels: ["docs"] });
  await page.goto(`/p/${project.id}/board`);
  const search = page.getByRole("textbox", { name: "Search tasks" });
  await expect(search).toBeVisible();
  // The filters on one row above it: the cards start in the upper third of the screen.
  const viewSwitch = (await page.getByRole("group", { name: "Board view" }).boundingBox())!;
  const box = (await search.boundingBox())!;
  expect(box.y - (viewSwitch.y + viewSwitch.height)).toBeLessThan(24);
  expect(box.y + box.height).toBeLessThan(page.viewportSize()!.height / 4);
  await expect(page.getByRole("button", { name: "New task" })).toBeVisible();
  // The way to the workflows is named, not a bare pencil.
  await expect(page.getByRole("link", { name: "Edit the workflows" })).toHaveText("Workflows");
  // Not floating over the cards: in the top row, with the project picker.
  const assistant = page.getByRole("link", { name: /Assistant/ }).filter({ visible: true });
  await expect(assistant).toHaveCount(1);
  expect((await assistant.boundingBox())!.y).toBeLessThan(viewSwitch.y);
});

test("a task of a workflow without buttons moves on from its card", async ({ page, project, api }) => {
  const docs = {
    name: "Docs",
    initial: "backlog",
    free_moves: true,
    states: [
      { id: "backlog", name: "Backlog" },
      { id: "writing", name: "Writing" },
      { id: "review", name: "Review" },
      { id: "done", name: "Done" },
    ],
    nodes: [],
    edges: [],
  };

  await api.call("PUT", `/projects/${project.id}/workflow`, docs);
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Describe the errors" });
  await api.call("POST", `/tasks/${task.id}/move`, { state: "writing" });

  await page.goto(`/p/${project.id}/board`);
  const card = turnView(page).getByRole("listitem").filter({ hasText: "Describe the errors" }).first();
  await expect(card).toContainText("Moved on by hand: Review is next.");
  await card.getByRole("button", { name: "Move to Review" }).click();
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${task.id}`)).state).toBe("review");
  await expect(card.getByRole("button", { name: "Move to Done" })).toBeVisible();
});
