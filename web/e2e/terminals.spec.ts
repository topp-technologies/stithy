import { expect, isPhone, test, noWebgl } from "./fixtures";

// Terminals on a task: the account's shell in the task's worktree. What one
// showed is kept on the task when it closes.

test.beforeEach(async ({ page }) => {
  // Without WebGL xterm.js renders rows as DOM text the test can read.
  await page.addInitScript(noWebgl);
});

type Terminal = { id: string; number: number; ended_at: number | null; output_id: string | null };

test("open a terminal on a task, run something, and keep what it showed", async ({ page, project, api, shot }) => {
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Look around" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  // Not a button of its own: it's in the task's menu.
  await expect(page.getByRole("button", { name: "Open a terminal" })).toHaveCount(0);
  await page.getByRole("button", { name: "Task menu" }).click();
  await page.getByRole("menuitem", { name: "Open a terminal" }).click();
  await expect(page.getByRole("heading", { name: "Terminal 1" })).toBeVisible();
  await expect(page.getByText(/the assistant reads it in a workflow review/)).toBeVisible();

  const screen = page.locator(".xterm-rows");
  await page.locator(".xterm").click();
  // The shell may take a moment to start: type once its prompt is there.
  await expect(screen).not.toBeEmpty();
  await page.keyboard.type("echo hello-$STITHY_TASK_NUMBER from $(basename $PWD)");
  await page.keyboard.press("Enter");
  await expect(screen).toContainText(/hello-\d+ from /);
  await shot("task-terminal");

  // A second one lists on its own.
  const second = await api.call<Terminal>("POST", `/tasks/${task.id}/terminals`, { sandboxed: false });
  expect(second.number).toBe(2);

  await page.getByRole("button", { name: "Close terminal" }).click();
  // Back on the task: only the second is open.
  const open = page.getByRole("region", { name: "Open terminals" });
  await expect(open).toContainText("Terminal 2");
  await expect(open).not.toContainText("Terminal 1");

  const first = await api.call<{ terminals: Terminal[] }>("GET", `/tasks/${task.id}`);

  expect(first.terminals.map((t) => t.number)).toEqual([2]);

  // What it showed is on the timeline.
  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const story = page.getByRole("navigation", { name: "Timeline" });
  await expect(story.getByText(/Closed Terminal 1 after/)).toBeVisible();
  await story.getByRole("button", { name: /What Terminal 1 showed/ }).first().click();
  await expect(page.getByText(/hello-\d+ from/).first()).toBeVisible();

  // And a workflow review gets it: commands run by hand, with what the terminal showed.
  // (Workflow health records it, from the event the terminal's closing sends.)
  const byHand = async () => {
    const health = await api.call<{ recent: { kind: string; detail: string }[] }>("POST", "/plugins/workflow-health/call", {
      project: project.id,
      view: "health",
      name: "friction",
      args: { days: 30 },
    });

    return health.recent.filter((r) => r.kind === "by_hand").map((r) => r.detail).join("\n");
  };

  await expect.poll(byHand).toMatch(/In Terminal 1 .*\n[\s\S]*hello-\d+ from/);

  // Closing the other from the task's list.
  if (isPhone(page)) await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("region", { name: "Open terminals" }).getByRole("button", { name: "Close" }).click();
  await expect(page.getByRole("region", { name: "Open terminals" })).toHaveCount(0);
});

test("a terminal over the API: its SSH command, closed once", async ({ api, project }) => {
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "By hand" });
  const terminal = await api.call<Terminal>("POST", `/tasks/${task.id}/terminals`, { sandboxed: false });
  const view = await api.call<{ attach_command: string }>("GET", `/tasks/${task.id}/terminals/${terminal.id}`);
  expect(view.attach_command).toContain(`stithy-${terminal.id.replaceAll("-", "")}`);
  await api.call("POST", `/tasks/${task.id}/terminals/${terminal.id}/close`);
  const closed = await api.call<Terminal>("GET", `/tasks/${task.id}/terminals/${terminal.id}`);
  expect(closed.ended_at).not.toBeNull();
  // Closing twice says so.
  await expect(api.call("POST", `/tasks/${task.id}/terminals/${terminal.id}/close`)).rejects.toThrow(/closed already/);
});

test("the sandbox is offered only when the project's agents have one", async ({ page, project, api }) => {
  const task = await api.call<{ id: string; terminal_sandbox: boolean }>("POST", `/projects/${project.id}/tasks`, {
    title: "Sandbox?",
  });

  const detail = await api.call<{ terminal_sandbox: boolean }>("GET", `/tasks/${task.id}`);
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Task menu" }).click();
  const item = page.getByRole("menuitem", { name: "Terminal in the sandbox" });

  if (detail.terminal_sandbox) await expect(item).toBeVisible();
  else {
    await expect(item).toHaveCount(0);
    await expect(api.call("POST", `/tasks/${task.id}/terminals`, { sandboxed: true })).rejects.toThrow(/sandbox/);
  }
});
