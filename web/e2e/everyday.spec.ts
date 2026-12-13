import { expect, isPhone, PNG, tableView, test } from "./fixtures";

// Everyday use: the project picker, the board's columns, dialogs, labels,
// pasted files, the back button and the assistant beside every page.

interface Task {
  id: string;
  labels: string[];
}

test("outside a project the picker has All projects once", async ({ page, project }) => {
  test.skip(isPhone(page), "phones pick the project on the board's header");
  await page.goto("/projects");
  await page.getByRole("combobox", { name: "Project" }).click();
  const options = page.getByRole("option");
  await expect(options.filter({ hasText: project.name })).toHaveCount(1);
  await expect(options.filter({ hasText: /^All projects/ })).toHaveCount(1);
});

test("the board's table keeps where it was scrolled to after a task", async ({ page, project, api }) => {
  for (let i = 1; i <= 30; i++) await api.call("POST", `/projects/${project.id}/tasks`, { title: `Task ${i}` });
  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();
  const view = tableView(page);
  const rows = view.getByRole("table", { name: "Tasks" }).getByRole("rowgroup", { name: "Backlog" }).getByRole("row");
  // The group's heading row and the 30.
  await expect(rows).toHaveCount(31);
  const scroller = view.getByRole("table", { name: "Tasks" }).locator("xpath=ancestor::div[contains(@class, 'overflow-auto')][1]");
  await scroller.evaluate((el) => (el.scrollTop = 300));
  expect(await scroller.evaluate((el) => el.scrollTop)).toBeGreaterThan(250);

  // Opened and closed, a task leaves the board where it was.
  await view.getByRole("link", { name: "Task 20", exact: true }).click();
  await expect(page).toHaveURL(/\/tasks\//);
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page).toHaveURL(/\/board/);
  await expect(rows).toHaveCount(31);
  expect(await scroller.evaluate((el) => el.scrollTop)).toBeGreaterThan(250);
});

test("selecting text in a dialog and letting go outside it keeps it open", async ({ page, project }) => {
  test.skip(isPhone(page), "a mouse drag");
  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("button", { name: "New task" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New task" });
  const title = dialog.getByLabel("Title");
  await title.fill("Select me");
  const box = (await title.boundingBox())!;
  await page.mouse.move(box.x + box.width - 5, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(5, 5, { steps: 5 });
  await page.mouse.up();
  await expect(dialog).toBeVisible();
  // A click on the backdrop still closes it.
  await page.mouse.click(5, 5);
  await expect(dialog).toBeHidden();
});

test("labels: picked from the project's as you type, and taken off every task in settings", async ({ page, project, api, shot }) => {
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Old one", labels: ["backend", "bug"] });
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "New one" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
  const field = page.getByRole("combobox", { name: /^labels$/i }).filter({ visible: true });
  await field.click();
  const list = page.getByRole("listbox", { name: "Labels to pick" });
  await expect(list.getByRole("option")).toHaveText(["backend", "bug"]);
  await field.fill("b");
  await expect(list.getByRole("option").first()).toHaveText(/Create\s*b/);
  await field.fill("bu");
  await field.press("ArrowDown");
  await expect(list.getByRole("option", { name: "bug" })).toHaveAttribute("aria-selected", "true");
  await shot("label-picker");
  await field.press("Enter");
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${task.id}`)).labels).toEqual(["bug"]);

  await page.goto(`/p/${project.id}/settings#labels`);
  const used = page.getByRole("list", { name: "Labels in use" });
  await expect(used.getByRole("listitem")).toHaveCount(2);
  await expect(used.getByRole("listitem").filter({ hasText: "bug" })).toContainText("2 tasks");
  await used.getByRole("button", { name: "Remove the label bug" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove", exact: true }).click();
  await expect(used.getByRole("listitem")).toHaveCount(1);
  expect((await api.call<Task>("GET", `/tasks/${task.id}`)).labels).toEqual([]);
});

test("a picture pasted into a text field of the task page is attached to the task", async ({ page, project, api }) => {
  test.skip(isPhone(page), "pasting");
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Paste here" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const field = page.getByRole("combobox", { name: /^labels$/i }).filter({ visible: true });
  await field.focus();
  await field.evaluate((el, bytes) => {
    const data = new DataTransfer();
    data.items.add(new File([new Uint8Array(bytes)], "screenshot.png", { type: "image/png" }));
    el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, [...PNG]);
  await expect.poll(async () => (await api.call<{ name: string }[]>("GET", `/tasks/${task.id}/files`)).map((f) => f.name)).toEqual(["screenshot.png"]);
});

test("back goes up a level, not to where you came from", async ({ page, project, api }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Up from here" });
  // From the project's settings straight to a task: back leads to its board.
  await page.goto(`/p/${project.id}/settings`);
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Back", exact: true }).filter({ visible: true }).click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/board`));
});

test("the assistant is a button away on every page of the project, beside it on wide screens", async ({ page, project, api }) => {
  await page.goto(`/p/${project.id}/workflow`);

  if (isPhone(page)) {
    // No top bar: the menu has it.
    await page.getByRole("button", { name: "More", exact: true }).click();
    await page.getByRole("dialog", { name: "More" }).getByRole("link", { name: "Assistant" }).click();
    await expect(page).toHaveURL(/\/assistant$/);
    await expect(page.getByRole("heading", { name: "Assistant" })).toBeVisible();

    return;
  }

  const button = page.getByTitle("Ask the board assistant");
  await button.click();
  // Beside the workflow editor, and still there on the next page.
  const panel = page.getByRole("region", { name: "Board assistant" });
  await expect(panel.getByLabel("Message to the assistant")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Workflow" })).toBeVisible();
  await expect(button).toHaveAttribute("aria-pressed", "true");
  await page.goto(`/p/${project.id}/views/automations/automations`);
  await expect(panel).toBeVisible();
  // Beside a task's own Assistant tab it steps aside: one conversation in sight, not two.
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Ask here" });
  await page.goto(`/p/${project.id}/tasks/${task.id}?view=assistant`);
  await expect(page.getByRole("tab", { name: "Assistant" }).or(page.getByRole("button", { name: "Assistant", exact: true })).first()).toBeVisible();
  await expect(panel).toBeHidden();
  await expect(button).toHaveAttribute("aria-pressed", "false");
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await expect(panel).toBeVisible();
  await panel.getByRole("button", { name: "Close" }).click();
  await expect(panel).toBeHidden();
  await expect(button).toHaveAttribute("aria-pressed", "false");
});
