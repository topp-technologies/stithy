import type { FrameLocator, Page } from "@playwright/test";

import { expect, isPhone, test, turnView } from "./fixtures";

// Backlog, the plugin that comes with Stithy: its page beside the Board,
// every task waiting in its workflow's first column, in your order.

interface Task {
  id: string;
  number: number;
  title: string;
}

const frameOf = (page: Page): FrameLocator => page.frameLocator('iframe[title="Backlog, a view of Backlog"]');

test("the Backlog plugin's page: your order, which Up next reads, and bulk delete", async ({ page, project, api, shot }) => {
  const tasks: Task[] = [];

  for (const title of ["First idea", "Second idea", "Third idea"]) tasks.push(await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title }));

  await page.goto(`/p/${project.id}/views/backlog/backlog`);
  const backlog = frameOf(page);
  const order = backlog.getByRole("region", { name: "Your order" });
  await expect(order.getByRole("listitem")).toHaveText([/First idea/, /Second idea/, /Third idea/]);
  await shot("backlog");

  if (!isPhone(page)) {
    // Dragged by its handle above the first.
    const handle = order.getByRole("button", { name: `Drag #${tasks[2]!.number}` });
    const target = (await order.getByRole("listitem").first().boundingBox())!;
    const from = (await handle.boundingBox())!;
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x + 4, from.y - 10, { steps: 4 });
    await page.mouse.move(target.x + 30, target.y + 4, { steps: 12 });
    await page.mouse.up();
    await expect(order.getByRole("listitem")).toHaveText([/Third idea/, /First idea/, /Second idea/]);

    await page.goto(`/p/${project.id}/board`);
    await expect(turnView(page).getByRole("list", { name: "Up next" }).getByRole("listitem")).toHaveText([/Third idea/, /First idea/, /Second idea/]);
    // Up next links to it; the top bar has it beside the Board.
    await turnView(page).getByRole("link", { name: "Backlog →" }).click();
    await expect(page).toHaveURL(/\/views\/backlog\/backlog$/);
  }

  await order.getByLabel(`Select #${tasks[1]!.number}`).check();
  await backlog.getByRole("region", { name: "Selected tasks" }).getByRole("button", { name: "Delete" }).click();
  await backlog.getByRole("dialog", { name: "Delete 1 task?" }).getByRole("button", { name: "Delete" }).click();
  await expect(order.getByRole("listitem")).toHaveCount(2);
  await expect(order).not.toContainText("Second idea");

  // Search, by title, number or label.
  await backlog.getByLabel("Search the backlog").fill(`#${tasks[0]!.number}`);
  await expect(order.getByRole("listitem")).toHaveText([/First idea/]);
  // Or by a label, as the board's search.
  await api.call("PATCH", `/tasks/${tasks[2]!.id}`, { labels: ["security"] });
  await page.reload();
  await backlog.getByLabel("Search the backlog").fill("secur");
  await expect(order.getByRole("listitem").filter({ hasText: /idea/ })).toHaveText([/Third idea/]);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  expect(await backlog.locator("html").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);

  // On a phone too: a row's labels, and every facet behind Filters.
  if (isPhone(page)) {
    await backlog.getByLabel("Search the backlog").fill("");
    const third = order.getByRole("listitem").filter({ hasText: "Third idea" }).first();
    await expect(third.getByText("security")).toBeVisible();
    // The row's parts don't print over each other: the label sits inside the row, apart from the age.
    const chip = (await third.getByText("security").boundingBox())!;
    const age = (await third.getByText("now", { exact: true }).boundingBox())!;
    const rowBox = (await third.boundingBox())!;
    expect(chip.x + chip.width <= age.x || age.y >= chip.y + chip.height || chip.y >= age.y + age.height).toBe(true);
    expect(age.x + age.width).toBeLessThanOrEqual(rowBox.x + rowBox.width);
    await backlog.getByRole("button", { name: /^Filters/ }).click();
    const facets = backlog.getByRole("dialog", { name: "Filters" });
    await expect(facets.getByText("Age")).toBeVisible();
    await facets.getByRole("button", { name: /^security\s*1$/ }).click();
    await facets.getByRole("button", { name: "Done", exact: true }).click();
    await expect(facets).toBeHidden();
    await expect(backlog.getByRole("button", { name: "Filters · 1" })).toBeVisible();
    await expect(order.getByRole("listitem").filter({ hasText: /idea/ })).toHaveText([/Third idea/]);
  }
});

test("opening a task from the backlog, and a new task from it", async ({ page, project, api }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Open me" });
  await page.goto(`/p/${project.id}/views/backlog/backlog`);
  const backlog = frameOf(page);

  await backlog.getByRole("button", { name: "New task" }).click();
  const dialog = backlog.getByRole("dialog", { name: "New task" });
  await dialog.getByLabel("Title").fill("Written in the backlog");
  // A plugin's frame can't upload: files are added on the task's page.
  await expect(dialog.getByRole("button", { name: /Attach/ })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Create task" }).click();
  await expect(backlog.getByRole("region", { name: "Your order" })).toContainText("Written in the backlog");

  await backlog.getByRole("button", { name: new RegExp(`#${task.number} Open me`) }).click();
  await expect(page).toHaveURL(new RegExp(`/tasks/${task.id}`));
});

