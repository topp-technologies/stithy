import { expect, isPhone, test, turnView } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { makeRepo } from "./repos";

interface Task {
  id: string;
  state: string;
}

test("the board opens on whose turn: what waits for you, with its buttons, and what comes next", async ({ page, project, api, shot }) => {
  // A workflow whose review is yours: its buttons are for people.
  const flow = await api.compose<{ states: { id: string; name: string }[] }>("review");
  await api.call("PUT", `/projects/${project.id}/workflow`, flow);
  const review = flow.states.find((s) => /review/i.test(s.name))!;
  const done = flow.states.at(-1)!;
  const waiting = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Check the parser" });
  await api.call("POST", `/tasks/${waiting.id}/move`, { state: review.id });
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "Write the changelog" });
  const old = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Old work" });
  await api.call("POST", `/tasks/${old.id}/move`, { state: done.id });

  await page.goto(`/p/${project.id}/board`);
  await expect(page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Whose turn" })).toHaveAttribute("aria-pressed", "true");

  // In review: your turn, with the workflow's buttons for people right on the card.
  const view = turnView(page);
  const yours = view.getByRole("list", { name: "Your turn" });
  const card = yours.getByRole("listitem").filter({ hasText: "Check the parser" });
  await expect(card).toContainText(review.name);
  await expect(card).toContainText(/waits (now|\dm)/);
  const press = card.getByRole("button");
  await expect(press.first()).toBeVisible();

  // The backlog: up next, with the button that starts it. Done is a line.
  await expect(view.getByRole("list", { name: "Up next" })).toContainText("Write the changelog");
  // Its button stays on the screen, also on a phone, however long the title.
  await api.call("POST", `/projects/${project.id}/tasks`, { title: "A title long enough to need far more room than a phone has across, and then some" });
  const row = view.getByRole("list", { name: "Up next" }).getByRole("listitem").filter({ hasText: "A title long enough" });
  await expect(row.getByRole("button")).toBeVisible();
  const button = (await row.getByRole("button").boundingBox())!;
  expect(button.x + button.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  await expect(view.getByLabel("Done tasks", { exact: true })).toContainText("1 today");
  await shot("whose-turn");

  // A button on the card moves the task on, without opening it.
  const label = (await press.last().textContent()) ?? "";
  await press.last().click();
  const dialog = view.getByRole("dialog");

  if (await dialog.waitFor({ timeout: 2_000 }).then(() => true, () => false)) await dialog.getByRole("button", { name: label, exact: true }).click();
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${waiting.id}`)).state).not.toBe(review.id);
  await expect(yours.getByText("Check the parser")).toHaveCount(0);

  // The other view is one click away, and remembered.
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();
  await page.reload();
  await expect(page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" })).toHaveAttribute("aria-pressed", "true");
});

test("in a workflow moved by hand, a task between backlog and done waits for you", async ({ page, project, api }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Sort the inbox" });
  await api.call("POST", `/tasks/${task.id}/move`, { state: "review" });
  await page.goto(`/p/${project.id}/board`);

  const card = turnView(page).getByRole("list", { name: "Your turn" }).getByRole("listitem").filter({ hasText: "Sort the inbox" });
  await expect(card).toContainText("Moved on by hand: Done is next.");
  // How far along: the card carries the workflow's columns, this one marked.
  await expect(card.getByRole("img", { name: /^Column \d+ of \d+: Review$/ })).toBeVisible();
  await card.getByRole("link", { name: "Open" }).click();
  await expect(page).toHaveURL(new RegExp(`/tasks/${task.id}$`));
});

// Plugins come and go here, so on a daemon of the test's own.
test("Whose turn and Table are plugins: removed, the board says where to get a view", async ({ browser, page }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `no-views-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });

    // The marketplace lists them under Board & tasks, installed.
    await p.goto("/marketplace/board");
    const views = p.getByRole("list", { name: "Board & tasks" }).getByRole("listitem");
    const card = (name: string) => views.filter({ has: p.getByRole("link", { name, exact: true }) });
    await expect(card("Whose turn")).toContainText("Installed");
    await expect(card("Table")).toContainText("Installed");

    // With Table gone, the board has no views to switch between.
    await own.api.call("DELETE", "/plugins/table");
    await p.goto(`/p/${project.id}/board`);
    await expect(turnView(p).getByText("The backlog is empty.")).toBeVisible();
    await expect(p.getByRole("group", { name: "Board view" })).toHaveCount(0);

    // With neither, it says so and leads to the marketplace.
    await own.api.call("DELETE", "/plugins/whose-turn");
    await p.reload();
    await expect(p.getByText("No board view is installed")).toBeVisible();
    await p.getByRole("link", { name: "Board views in the marketplace" }).click();
    await expect(p).toHaveURL(/\/marketplace\/board$/);
  } finally {
    await own.close();
  }
});
