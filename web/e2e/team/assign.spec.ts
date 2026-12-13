import type { Page } from "@playwright/test";

import { e2eEnv } from "../env";
import { choose, expect, isPhone, tableView, test, turnView } from "../fixtures";

// Assigning tasks (with several users): to a member on the task page, the
// avatar on the card, the person filter (board and backlog), and what waits
// on their tasks is theirs.

type Task = { id: string; number: number; assignee_id: string | null };

type Session = { id: string; state: string };

let added = 0;

test("a task is assigned to a member, who sees it as theirs", async ({ page, browser, project, api, shot }) => {
  const username = `dana-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "danas-password-1";
  const dana = await api.call<{ id: string }>("POST", "/users", { username, password, display_name: "Dana" });
  await api.call("PUT", `/projects/${project.id}/members/${dana.id}`, { role: "member" });
  const mine = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Fix the login" });
  const other = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Write the docs" });

  // On the task page: Assign → Dana; the timeline says so.
  await page.goto(`/p/${project.id}/tasks/${mine.id}`);
  await choose(page.getByRole("combobox", { name: "Assign" }).filter({ visible: true }), /^Dana/);
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${mine.id}`)).assignee_id).toBe(dana.id);
  await expect(page.getByRole("combobox", { name: "Assigned to Dana" }).filter({ visible: true })).toBeVisible();
  await shot("team-task-assigned");

  // Her initials on the card.
  await page.goto(`/p/${project.id}/board`);
  const view = turnView(page);
  await expect(view.locator('[title="Assigned to Dana"]').filter({ visible: true }).first()).toBeVisible();
  // In her own colour, so two people's initials differ at a glance.
  const initials = view.locator('[title="Assigned to Dana"] [data-color]').filter({ visible: true }).first();
  const colour = await initials.getAttribute("data-color");
  expect(await initials.evaluate((e) => getComputedStyle(e).color)).toBe(`rgb(${[1, 3, 5].map((i) => parseInt(colour!.slice(i, i + 2), 16)).join(", ")})`);

  // The person filter: Dana's tasks, then nobody's; the same as a facet in the backlog.
  await choose(page.getByRole("combobox", { name: "Person" }), /^Dana/);
  await expect(view.getByText("Fix the login").filter({ visible: true }).first()).toBeVisible();
  await expect(view.getByText("Write the docs").filter({ visible: true })).toHaveCount(0);
  await shot("team-board-person");
  await choose(page.getByRole("combobox", { name: "Person" }), "Nobody");
  await expect(view.getByText("Write the docs").filter({ visible: true }).first()).toBeVisible();
  await expect(view.getByText("Fix the login").filter({ visible: true })).toHaveCount(0);
  await choose(page.getByRole("combobox", { name: "Person" }), "Everyone");
  // The Backlog plugin's page, in its frame.
  await page.goto(`/p/${project.id}/views/backlog/backlog`);
  const backlog = page.frameLocator('iframe[title="Backlog, a view of Backlog"]');

  // On a phone every facet is behind Filters.
  if (isPhone(page)) {
    await backlog.getByRole("button", { name: /^Filters/ }).click();
    await backlog.getByRole("dialog", { name: "Filters" }).getByRole("button", { name: /^Dana\s*1$/ }).click();
    await backlog.getByRole("dialog", { name: "Filters" }).getByRole("button", { name: "Close" }).click();
  } else await backlog.getByRole("complementary", { name: "Filters" }).getByRole("button", { name: /^Dana\s*1$/ }).click();
  await expect(backlog.getByRole("button", { name: /Fix the login/ }).filter({ visible: true })).toHaveCount(1);
  await expect(backlog.getByRole("button", { name: /Write the docs/ }).filter({ visible: true })).toHaveCount(0);

  // She signs in: "My tasks" shows hers alone.
  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });
  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);
  const hers = await context.newPage();
  await hers.goto(`/p/${project.id}/board`);
  const herView = turnView(hers);
  await expect(herView.getByText("Write the docs").filter({ visible: true }).first()).toBeVisible();
  await choose(hers.getByRole("combobox", { name: "Person" }), "My tasks");
  await expect(herView.getByText("Write the docs").filter({ visible: true })).toHaveCount(0);
  await expect(herView.getByText("Fix the login").filter({ visible: true }).first()).toBeVisible();
  await context.close();

  // An agent of her task waits: it isn't counted as needing the admin.
  const started = await api.call<Session>("POST", `/tasks/${mine.id}/sessions`, { harness: "claude" });
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("idle");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "ask npm install sharp" });
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state).toBe("waiting");
  await page.goto(`/p/${project.id}/board`);
  await page.getByRole("button", { name: /^Agents in your projects:/ }).first().click();
  const agents = page.getByRole("dialog", { name: "Agents" });
  const theirs = agents.getByRole("region", { name: /WAITS FOR OTHERS/ });
  await expect(theirs.getByRole("listitem").filter({ hasText: project.name })).toHaveCount(1);
  await expect(agents.getByRole("region", { name: /NEEDS YOU/ }).getByRole("listitem").filter({ hasText: project.name })).toHaveCount(0);
  await api.call("POST", `/sessions/${started.id}/stop`);

  // Without her, the task is nobody's.
  await api.call("DELETE", `/projects/${project.id}/members/${dana.id}`);
  expect((await api.call<Task>("GET", `/tasks/${mine.id}`)).assignee_id).toBeNull();
  expect((await api.call<Task>("GET", `/tasks/${other.id}`)).assignee_id).toBeNull();
});

test("a member of one project can choose to hear only of their own tasks there", async ({ browser, page, project, api }) => {
  const username = `erin-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "erins-password-1";
  const erin = await api.call<{ id: string }>("POST", "/users", { username, password });
  await api.call("PUT", `/projects/${project.id}/members/${erin.id}`, { role: "member" });

  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });
  expect((await context.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);
  const hers = await context.newPage();
  await hers.goto("/settings/notifications");
  await choose(hers.getByLabel(`Notifications from ${project.name}`), "Only mine");
  await expect(hers.getByLabel(`Notifications from ${project.name}`)).toHaveText("Only mine");
  await context.close();
});

test("a member looks at the workflow; only owners change it", async ({ browser, page, project, api }) => {
  const username = `finn-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "finns-password-1";
  const finn = await api.call<{ id: string }>("POST", "/users", { username, password });
  await api.call("PUT", `/projects/${project.id}/members/${finn.id}`, { role: "member" });

  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() ?? undefined });
  const login = await context.request.post("/api/auth/login", { data: { username, password } });
  expect(login.ok()).toBe(true);
  const his = await context.newPage();
  await his.goto(`/p/${project.id}/workflow`);
  await expect(his.getByText("Only the project's owners and admins change its workflows.")).toBeVisible();
  await expect(his.getByRole("button", { name: "Add column" })).toHaveCount(0);
  await expect(his.getByRole("button", { name: "New workflow" })).toHaveCount(0);

  // The server says no too.
  // SAFETY: the login answer, SessionInfo in the server's bindings.
  const csrf = ((await login.json()) as { csrf_token: string }).csrf_token;
  const workflow = await api.call<object>("GET", `/projects/${project.id}/workflow`);
  const put = await context.request.put(`/api/projects/${project.id}/workflow`, { data: workflow, headers: { "x-csrf-token": csrf } });
  expect(put.status()).toBe(403);
  await context.close();
});

test("a long list of others' tasks scrolls the board alone, not the page as well", async ({ page, project, api }) => {
  const username = `erin-${process.pid}-${++added}-${test.info().project.name}`;
  const erin = await api.call<{ id: string }>("POST", "/users", { username, password: "erins-password-1", display_name: "Erin" });
  await api.call("PUT", `/projects/${project.id}/members/${erin.id}`, { role: "member" });

  for (let i = 1; i <= 16; i++) {
    const t = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: `Erin's task ${i}`, assignee_id: erin.id });
    await api.call("POST", `/tasks/${t.id}/move`, { state: "review" });
  }

  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByRole("list", { name: "Someone else's turn" }).getByRole("listitem")).toHaveCount(16);

  // The initials' hidden names ("Assigned to Erin") stay inside the board's scrolling area: in Whose turn's frame, and nothing on the page scrolls.
  const frame = page.frames().find((f) => f.url().includes("/plugins/whose-turn/"))!;

  const scrolling = (where: { evaluate: Page["evaluate"] }) =>
    where.evaluate(() =>
      [document.scrollingElement!, ...document.querySelectorAll("*")].filter((e) => {
        const y = getComputedStyle(e).overflowY;

        return (e === document.scrollingElement || y === "auto" || y === "scroll") && e.scrollHeight > e.clientHeight + 1;
      }).length,
    );

  expect(await scrolling(frame)).toBe(1);
  expect(await scrolling(page)).toBe(0);

  // In the table, what happens now on her task is hers to do, not yours.
  await page.getByRole("group", { name: "Board view" }).getByRole("button", { name: "Table" }).click();
  const row = tableView(page).getByRole("table", { name: "Tasks" }).getByRole("row").filter({ hasText: "Erin's task 1" }).first();
  await expect(row).toBeVisible();
  await expect(row).not.toContainText("your turn");
  await expect(row).not.toContainText("asks you");
});
