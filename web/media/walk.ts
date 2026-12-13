import { existsSync, readdirSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { expect, type Page } from "@playwright/test";

import type { Api } from "../e2e/fixtures";

import { beat, point, press } from "./stage";

// The steps of the example project's workflow (Plan → Build → Review), done
// as a person does them, for the demo agent to answer.

export interface Example {
  id: string;
  /** The task's id by its title. */
  task: (title: string) => Promise<string>;
  /** The task's state (its column's id: "plan_review"). */
  state: (title: string) => Promise<string>;
}

interface BoardTask {
  id: string;
  title: string;
  state: string;
}

/** The tutorial's example project (made once, without the tour). */
export async function example(api: Api): Promise<Example> {
  const projects = await api.call<{ id: string; tutorial: boolean }[]>("GET", "/projects");
  const id = projects.find((p) => p.tutorial)?.id ?? (await api.call<{ id: string }>("POST", "/tutorial")).id;

  const find = async (title: string) => {
    const board = await api.call<{ tasks: BoardTask[] }>("GET", `/projects/${id}/board`);
    const task = board.tasks.find((t) => t.title === title);

    if (!task) throw new Error(`no task "${title}"`);

    return task;
  };

  return { id, task: async (t) => (await find(t)).id, state: async (t) => (await find(t)).state };
}

/**
 * More tasks on the example's board, so its pictures show a project in full swing: a backlog, plans and
 * work waiting for review, work done. Only columns where nothing starts by itself (Planning and Building
 * would start the demo agent, which knows only the example's own tasks).
 */
const MORE: [string, string, string[]][] = [
  ["Keyboard shortcuts for new items", "backlog", ["feature"]],
  ["Sync the list across browser tabs", "backlog", ["feature"]],
  ["`localStorage` full on very long lists", "backlog", ["bug"]],
  ["Drag items to reorder them", "backlog", ["feature"]],
  ["Export the list as Markdown", "plan_review", ["feature"]],
  ["Trim spaces around new items", "code_review", ["bug"]],
  ["German translation", "code_review", ["i18n"]],
  ["Set up `node --test`", "done", ["chore"]],
  ["A hint when the list is empty", "done", ["feature"]],
  ["Focus ring on the checkboxes", "done", ["bug", "a11y"]],
  ["Favicon and page title", "done", []],
];

export async function busyBoard(api: Api, ex: Example) {
  for (const [title, state, labels] of MORE) {
    const task = await api.call<{ id: string }>("POST", `/projects/${ex.id}/tasks`, { title, labels });

    if (state !== "backlog") await api.call("POST", `/tasks/${task.id}/move`, { state });
  }
}

/** The runner's checkouts of the server's worktree `name` (`<name>-<key>` in its data), a few levels down. */
function runnerCheckouts(dataDir: string, name: string) {
  const found: string[] = [];

  const look = (dir: string, depth: number) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (!entry.isDirectory() || entry.name === ".git") continue;

      const path = join(dir, entry.name);

      if (entry.name.startsWith(`${name}-`) && existsSync(join(path, ".git"))) found.push(path);
      else if (depth > 0) look(path, depth - 1);
    }
  };

  // The daemon's runner keeps its files beside the daemon's data (e2e/own-daemon.ts).
  const runner = join(dirname(dataDir), "runner", "data");

  if (existsSync(runner)) look(runner, 4);

  return found;
}

/**
 * A test that takes a quarter of an hour, in the task's own worktree (made when planning starts):
 * its builder is then "at work" for the pictures, while other tasks' tests stay quick. Its agent
 * works in the runner's checkout of it, already there: the test goes there too.
 */
export async function slowTests(api: Api, dataDir: string, ex: Example, title: string) {
  const id = await ex.task(title);
  const tasks = (await api.call<{ tasks: { id: string; worktree_id: string | null }[] }>("GET", `/projects/${ex.id}/board`)).tasks;
  const worktree = tasks.find((t) => t.id === id)?.worktree_id;
  const all = await api.call<{ id: string; path: string }[]>("GET", `/projects/${ex.id}/worktrees`);
  const path = all.find((w) => w.id === worktree)?.path;

  if (!path) throw new Error(`"${title}" has no worktree yet`);
  const slow = 'import { test } from "node:test";\n\ntest("the whole list, a thousand times", () => new Promise((done) => setTimeout(done, 15 * 60_000)));\n';

  for (const dir of [path, ...runnerCheckouts(dataDir, basename(path))]) writeFileSync(join(dir, "test/slow.test.js"), slow);
}

interface SessionRow {
  task_id: string | null;
  state: string;
  activity: string | null;
}

/** The sessions of a task. */
async function sessionsOf(api: Api, ex: Example, title: string) {
  const id = await ex.task(title);

  return (await api.call<{ sessions: SessionRow[] }>("GET", `/projects/${ex.id}/sessions`)).sessions.filter((s) => s.task_id === id);
}

/** Waits until the agents of these tasks are running their (slow) tests. */
export async function testing(api: Api, ex: Example, titles: string[]) {
  const busy = async () => {
    const each = await Promise.all(titles.map((t) => sessionsOf(api, ex, t)));

    return each.every((list) => list.some((s) => s.state === "working" && /node --test/.test(s.activity ?? "")));
  };

  await expect.poll(busy, { timeout: 60_000, intervals: [500] }).toBe(true);
}

/**
 * Agents at work on the board, with the demo agent alone: the tasks are planned, then approved one
 * after another, each once the one before is running its slow tests.
 */
export async function atWork(page: Page, api: Api, dataDir: string, ex: Example, titles: string[]) {
  for (const title of titles) {
    await page.goto(`/p/${ex.id}/tasks/${await ex.task(title)}`);
    await confirmIn(page, "Start planning");
    await openSession(page);
    await through(page, ex, title, "plan_review");
    await slowTests(api, dataDir, ex, title);
  }

  for (const title of titles) {
    // Approved once the planner has finished its turn, as a person reading the plan would.
    await expect.poll(async () => (await sessionsOf(api, ex, title)).every((s) => s.state !== "working"), { timeout: 30_000, intervals: [300] }).toBe(true);
    await page.goto(`/p/${ex.id}/tasks/${await ex.task(title)}`);
    await confirmIn(page, "Approve plan");
    await testing(api, ex, [title]);
  }
}

/** A task that has waited `days` days in its column, so the board counts it stuck (only the database makes a task old). */
export async function waitedLong(dataDir: string, ex: Example, title: string, days: number) {
  const id = await ex.task(title);
  const db = new DatabaseSync(join(dataDir, "stithy.db"));

  db.prepare("UPDATE tasks SET state_entered_at = state_entered_at - ?, stage_entered_at = stage_entered_at - ? WHERE id = ?").run(days * 86_400, days * 86_400, id);
  db.close();
}

/**
 * Two weeks of the example project's history for Pulse's charts: its tasks made over the last
 * thirteen days, those done finished on days of their own, the open ones in their column for hours. Only what the API can't set, in the
 * daemon's database. It returns what puts the times back, for the scenes after it.
 */
export function twoWeeks(dataDir: string, ex: Example): () => void {
  const db = new DatabaseSync(join(dataDir, "stithy.db"));
  // SAFETY: the columns selected, as the tasks table has them.
  const rows = db.prepare("SELECT id, state, state_entered_at, created_at FROM tasks WHERE project_id = ? ORDER BY number").all(ex.id) as { id: string; state: string; state_entered_at: number; created_at: number }[];
  // Days back each task was made, and how many days later the done ones were finished.
  const MADE = [13, 12, 12, 10, 9, 9, 8, 6, 5, 5, 4, 3, 2, 2, 1, 0];
  const TOOK = [2, 1, 3, 1, 2, 4, 1, 2];
  // How long the open ones have been in their column, in hours (one already waits for days).
  const SAT = [0.4, 3, 9, 0.7, 20, 36, 5, 1.5, 14, 0.2, 28, 2];
  const set = db.prepare("UPDATE tasks SET created_at = ?, state_entered_at = ? WHERE id = ?");

  rows.forEach((row, k) => {
    const made = row.created_at - MADE[k % MADE.length]! * 86_400;
    const entered = row.state === "done" ? Math.min(row.state_entered_at, made + TOOK[k % TOOK.length]! * 86_400) : row.state_entered_at - Math.round(SAT[k % SAT.length]! * 3600);

    set.run(Math.min(made, entered), entered, row.id);
  });
  db.close();

  return () => {
    const back = new DatabaseSync(join(dataDir, "stithy.db"));
    const undo = back.prepare("UPDATE tasks SET created_at = ?, state_entered_at = ? WHERE id = ?");

    for (const row of rows) undo.run(row.created_at, row.state_entered_at, row.id);

    back.close();
  };
}

/** A button that may also ask again in a dialog of the same name. */
export async function confirmIn(page: Page, name: string) {
  await press(page, page.getByRole("button", { name, exact: true }).locator("visible=true").first());
  const dialog = page.getByRole("dialog", { name });

  // isVisible doesn't wait: give the dialog (or the button's work) a moment to show.
  await dialog.waitFor({ timeout: 5000 }).catch(() => {});

  if (await dialog.isVisible()) {
    await beat(page, 600);
    await press(page, dialog.getByRole("button", { name, exact: true }));
  }
}

/** "Request changes" on the task's page, with what to change if it asks. */
export async function sendBack(page: Page, why: string) {
  await press(page, page.getByRole("button", { name: "Request changes", exact: true }).locator("visible=true").first());
  const dialog = page.getByRole("dialog", { name: /Request changes/ });
  // It asks what to change; isVisible doesn't wait, so wait for it.
  await dialog.waitFor();
  const box = dialog.getByRole("textbox").first();

  if (await box.isVisible()) await box.fill(why);

  await press(page, dialog.getByRole("button", { name: /Request changes|Send/ }).last());
  await dialog.waitFor({ state: "hidden" });
}

/** Waits until the task is in `state`. */
export async function until(ex: Example, title: string, state: string, timeout = 90_000) {
  await expect.poll(() => ex.state(title), { timeout, intervals: [500] }).toBe(state);
}

/** Opens the task's newest session from the task page's side panel. */
export async function openSession(page: Page) {
  const link = page.getByRole("complementary").getByRole("link").filter({ hasText: /^#\d/ }).first();
  const fallback = page.locator('a[href*="/sessions/"]').locator("visible=true").last();
  const target = (await link.isVisible().catch(() => false)) ? link : fallback;

  await expect(target).toBeVisible();
  await press(page, target);
}

/** The page of the task's newest session (where the task page has no room to list them: phones). */
export async function sessionUrl(api: Api, ex: Example, title: string) {
  const task = await ex.task(title);
  const list = await api.call<{ sessions: { id: string; task_id: string | null; updated_at: number }[] }>("GET", `/projects/${ex.id}/sessions`);
  const newest = list.sessions.filter((s) => s.task_id === task).sort((a, b) => b.updated_at - a.updated_at)[0];

  if (!newest) throw new Error(`no session on "${title}"`);

  return `/p/${ex.id}/sessions/${newest.id}`;
}

/** How the agent's permission question is answered: "Allow" in a chat, "Allow once" in a terminal. */
export const ALLOW = /^Allow( once)?$/;

/** Answers the agent's permission question, once it asks. */
export async function allow(page: Page, timeout = 60_000) {
  const button = page.getByRole("button", { name: ALLOW }).locator("visible=true").first();

  await expect(button).toBeVisible({ timeout });
  await beat(page, 900);
  await press(page, button);
}

/** Waits until the task is in `state`, allowing what the agent asks on the way. */
export async function through(page: Page, ex: Example, title: string, state: string, timeout = 90_000) {
  const ask = page.getByRole("button", { name: ALLOW }).locator("visible=true").first();

  await expect
    .poll(
      async () => {
        if (await ask.isVisible().catch(() => false)) await ask.click().catch(() => {});

        return ex.state(title);
      },
      { timeout, intervals: [700] },
    )
    .toBe(state);
}

/** Back in the browser's history (no reload) until the task's page. */
export async function backToTask(page: Page) {
  for (let i = 0; i < 4 && !/\/tasks\/[^/]+$/.test(new URL(page.url()).pathname); i++) await page.goBack();

  await expect(page).toHaveURL(/\/tasks\/[^/?]+(\?.*)?$/);
}

/**
 * The demo agent in its own terminal, asking before it runs the tests: a session started as Terminal
 * (sessions are chats unless one picks it), planning the task.
 */
export async function terminalSession(page: Page, api: Api, ex: Example, title: string) {
  const session = await api.call<{ id: string }>("POST", `/projects/${ex.id}/sessions`, {
    harness: "demo",
    terminal: true,
    title,
    prompt: `${title}: investigate the codebase and write an implementation plan.`,
  });

  await page.goto(`/p/${ex.id}/sessions/${session.id}`);
  await expect(page.getByRole("button", { name: "Allow once" }).locator("visible=true").first()).toBeVisible({ timeout: 60_000 });
  await press(page, page.getByRole("group", { name: "View" }).getByRole("button", { name: /Terminal/ }).locator("visible=true").first());
  await expect(page.locator(".xterm").locator("visible=true").first()).toBeVisible();
}

/** Points at things without clicking, so a viewer's eye follows. */
export const glance = point;
