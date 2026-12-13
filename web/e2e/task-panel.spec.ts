import { attach, choose, expect, isPhone, PNG, test, turnView } from "./fixtures";

interface Task {
  id: string;
  labels: string[];
}

test("a task opens as a page: its timeline, the task and its details", async ({ page, project, api, shot }) => {
  const first = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Priorities", description: "High, normal, low." });
  await page.goto(`/p/${project.id}/board`);

  await turnView(page).getByRole("list", { name: "Up next" }).getByRole("link", { name: /Priorities/ }).click();
  await expect(page).toHaveURL(/\/tasks\//);
  await expect(page.getByRole("heading", { name: "Priorities" })).toBeVisible();
  await expect(page.getByText("High, normal, low.")).toBeVisible();

  // The timeline: a column next to the task, a tab on a phone.
  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const story = page.getByRole("navigation", { name: "Timeline" });
  await expect(story).toBeVisible();
  await expect(story.getByRole("button", { name: /Backlog/ })).toHaveAttribute("aria-current", "true");
  await shot("task-page");
  // One person: nothing to assign.
  await expect(page.getByRole("combobox", { name: "Assign" })).toHaveCount(0);

  if (isPhone(page)) {
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
    await page.getByRole("tab", { name: "Details" }).click();
  }

  // Labels are edited with the details.
  const labels = page.getByLabel(/^labels$/i).filter({ visible: true });
  await labels.fill("feature");
  await labels.press("Enter");
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${first.id}`)).labels).toEqual(["feature"]);

  // Its column pill moves it: the menu marks where it is.
  const state = page.getByRole("combobox", { name: "State" });
  await expect(state).toHaveText("Backlog");
  await state.click();
  const menu = page.getByRole("listbox", { name: "Move to" });
  await expect(menu.getByRole("option", { selected: true })).toHaveText("Backlog");
  await expect(menu.getByRole("option", { selected: true })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("option", { name: "In progress" })).toBeFocused();
  await shot("task-state-menu");
  await page.keyboard.press("Enter");
  await expect(state).toHaveText("In progress");

  // The move is a step in its timeline.
  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  await expect(story.getByRole("region", { name: "In progress" })).toBeVisible();

  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page).toHaveURL(/\/board$/);
});

test("the timeline: steps with something to show open, the rest are small lines", async ({ page, project, api, shot }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Quiet steps" });
  await api.call("POST", `/tasks/${task.id}/move`, { state: "in_progress" });
  await api.call("POST", `/tasks/${task.id}/notes`, { text: "Check the rounding first.\n\nThen the totals." });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const story = page.getByRole("navigation", { name: "Timeline" });
  // The move has nothing of its own to show: a line to read, not to open.
  await expect(story.getByText(/Moved to In progress/)).toBeVisible();
  await expect(story.getByRole("button", { name: /Moved to In progress/ })).toHaveCount(0);
  await expect(story.getByRole("button", { name: /^Created/ })).toHaveCount(0);
  await shot("timeline-quiet");

  if (isPhone(page)) expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  // The note opens with all of it; Earlier passes over the quiet steps.
  await story.getByRole("button", { name: /Note: Check the rounding first/ }).click();
  await expect(page.getByText("Then the totals.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Earlier" })).toBeDisabled();
});

test("an agent opened from a task opens next to it on wide screens, the task stays", async ({ page, project, api, shot }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Rounding rules" });
  const session = await api.call<{ id: string; number: number }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hi" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
  await page.getByRole("link", { name: new RegExp(`#${session.number}`) }).click();
  await expect(page).toHaveURL(new RegExp(`/sessions/${session.id}`));

  // A phone shows one page at a time.
  if (isPhone(page)) return;
  const panel = page.getByRole("region", { name: "Session", exact: true });
  await expect(panel).toBeVisible();
  // The task is still there, beside the panel, not the board.
  await expect(page.getByText("THE TASK", { exact: true })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Rounding rules" })).toHaveCount(2);
  await expect(page.getByRole("region", { name: /^Backlog/ })).toHaveCount(0);
  // The top bar stays on the board, which the task belongs to.
  const apps = page.getByRole("navigation", { name: "Applications" });
  await expect(apps.getByRole("link", { name: "Board" })).toHaveAttribute("aria-current", "page");
  await expect(apps.getByRole("link", { name: /^Agents/ })).not.toHaveAttribute("aria-current", "page");
  await shot("task-with-agent-panel");

  // Closing the panel goes back to the task.
  await panel.getByRole("button", { name: "Close" }).click();
  await expect(page).toHaveURL(new RegExp(`/tasks/${task.id}`));
  await expect(panel).toHaveCount(0);
  await expect(page.getByText("THE TASK", { exact: true })).toBeVisible();
  await expect(apps.getByRole("link", { name: "Board" })).toHaveAttribute("aria-current", "page");
});

test("an agent opened from the agents list keeps Agents marked in the top bar", async ({ page, project, api }) => {
  test.skip(isPhone(page), "the top bar is for wide screens");
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Listed" });
  const session = await api.call<{ id: string; number: number }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hi" });
  await page.goto(`/p/${project.id}/sessions`);
  await page.getByRole("link", { name: new RegExp(`#${session.number}`) }).first().click();
  await expect(page.getByRole("region", { name: "Session", exact: true })).toBeVisible();
  const apps = page.getByRole("navigation", { name: "Applications" });
  await expect(apps.getByRole("link", { name: /^Agents/ })).toHaveAttribute("aria-current", "page");
  await expect(apps.getByRole("link", { name: "Board" })).not.toHaveAttribute("aria-current", "page");
});

test("deleting a task stops its agent and deletes its sessions, after saying so", async ({ page, project, api, shot }) => {
  const title = `Obsolete idea ${isPhone(page) ? "phone" : "desktop"}`;
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title });
  const session = await api.call<{ id: string }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hi" });
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");
  // The bell tells of its agent, which waits.
  const told = async () => (await api.call<{ items: { body: string; url: string }[] }>("GET", "/inbox")).items.find((i) => i.body.includes(title));
  await expect.poll(async () => (await told())?.url, { timeout: 10_000 }).toContain(task.id);
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Task menu" }).click();
  await page.getByRole("menuitem", { name: "Delete task" }).click();
  const dialog = page.getByRole("dialog", { name: /Delete task #\d+\?/ });
  await expect(dialog.getByRole("list", { name: "Deleted with it" })).toContainText("its session (the running agent is stopped first)");
  await shot("delete-task", page);
  await dialog.getByRole("button", { name: "Delete task" }).click();
  await expect(page).toHaveURL(/\/board$/);
  await expect(turnView(page).getByRole("region", { name: "Up next" })).toBeVisible();
  // Gone from the board.
  await expect(page.getByRole("main").getByText(title)).toHaveCount(0);

  // What the bell told of its agent stays, leading nowhere now.
  if (isPhone(page)) {
    await page.getByRole("button", { name: /^More/ }).click();
    await page.getByRole("dialog", { name: "More" }).getByRole("button", { name: /Notifications/ }).click();
  } else {
    await page.getByRole("button", { name: /^Notifications/ }).click();
  }

  const item = page.getByRole("dialog", { name: "Notifications" }).getByRole("button", { name: new RegExp(title) });
  await expect(item).toContainText("Deleted since");
  await item.click();
  await expect(page).toHaveURL(/\/board$/);
  expect((await told())?.url).toBe("");
  const sessions = await api.call<{ sessions: { id: string }[] }>("GET", `/projects/${project.id}/sessions`);
  expect(sessions.sessions.map((s) => s.id)).not.toContain(session.id);
});

test("a running session can be deleted: it is stopped first", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const session = await api.call<{ id: string }>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    prompt: "hi",
  });

  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");
  await page.goto(`/p/${project.id}/sessions/${session.id}`);
  await page.getByRole("button", { name: "More session actions" }).click();
  await page.getByRole("menuitem", { name: "Delete session" }).click();
  const dialog = page.getByRole("dialog", { name: /Delete session #\d+\?/ });
  await expect(dialog).toContainText("The agent is running: it is stopped first.");
  await dialog.getByRole("button", { name: "Delete session" }).click();
  await expect(page).not.toHaveURL(new RegExp(session.id));
  const sessions = await api.call<{ sessions: { id: string }[] }>("GET", `/projects/${project.id}/sessions`);
  expect(sessions.sessions.map((s) => s.id)).not.toContain(session.id);
});

test("attach files to a task and send them to its agent", async ({ page, project, api, shot }) => {
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Broken layout" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  // No list until there are files: the "+" by the task's heading adds them.
  const section = page.getByRole("region", { name: "Attachments" });
  await expect(section).toHaveCount(0);

  await attach(page, [{ name: "layout.png", mimeType: "image/png", buffer: PNG }], "Photos");
  const picture = section.getByRole("img", { name: "layout.png" });
  await expect(picture).toBeVisible();
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(64);

  if (isPhone(page)) {
    await attach(page, [{ name: "console.log", mimeType: "text/plain", buffer: Buffer.from("TypeError\n") }], "File");
  } else {
    // Desktop: pasting anywhere on the page outside a text field adds files.
    await page.locator("body").evaluate(() => {
      const data = new DataTransfer();
      data.items.add(new File(["TypeError\n"], "console.log", { type: "text/plain" }));
      document.body.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
  }

  const files = section.getByRole("list", { name: "Files" });
  await expect(files).toContainText("console.log");
  await expect(section.getByRole("heading")).toContainText("2");
  await shot("task-attachments");

  // Downloads come back as sent; only pictures are shown inline.
  const listed = await api.call<{ id: string; name: string }[]>("GET", `/tasks/${task.id}/files`);
  const log = listed.find((f) => f.name === "console.log")!;
  const download = await page.request.get(`/api/tasks/${task.id}/files/${log.id}`);
  expect(await download.text()).toBe("TypeError\n");
  expect(download.headers()["content-type"]).toBe("application/octet-stream");
  expect(download.headers()["content-disposition"]).toBe('attachment; filename="console.log"');

  // The agent gets them with its first prompt.
  const session = await api.call<{ id: string }>("POST", `/tasks/${task.id}/sessions`, {
    harness: "claude",
    prompt: "fix the layout",
    task_files: true,
  });

  await expect
    .poll(async () => JSON.stringify(await api.call("GET", `/sessions/${session.id}/chat`)))
    .toMatch(/fix the layout\\n\\nAttached files:\\n- \/\S+-layout\.png\\n- \/\S+-console\.log/);

  // A confidential file is held back from a model in the cloud, and the agent is told.
  await choose(files.getByLabel("Label of console.log"), "Confidential");
  await expect.poll(async () => (await api.call<{ name: string; label: string }[]>("GET", `/tasks/${task.id}/files`)).find((f) => f.name === "console.log")?.label).toBe("confidential");
  const held = await api.call<{ id: string }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "look again", task_files: true });
  await expect
    .poll(async () => JSON.stringify(await api.call("GET", `/sessions/${held.id}/chat`)))
    .toMatch(/Held back, as your model may not read their label: \S+-console\.log \(confidential\)/);
  expect(JSON.stringify(await api.call("GET", `/sessions/${held.id}/chat`))).not.toMatch(/- \/\S+-console\.log/);

  await files.getByRole("button", { name: "Remove console.log" }).click();
  await page.getByRole("dialog", { name: "Remove console.log from the task?" }).getByRole("button", { name: "Remove" }).click();
  await expect(files).toHaveCount(0);
  await expect(picture).toBeVisible();
});
