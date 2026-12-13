import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { expect, isPhone, test, toolResult, turnView, type ToolArgs } from "./fixtures";

type Session = { id: string; number: number; state: string; role: string | null };

type Node = { id: string; type: string; prompt?: string; role?: string | null };

/** Calls one of Stithy's tools as the given agent (the fake Claude kept its token). */
async function asAgent(page: Page, session: Session, tool: string, args: ToolArgs) {
  const file = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);
  await expect.poll(() => existsSync(file)).toBe(true);
  const launch = JSON.parse(readFileSync(file, "utf8"));

  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${tool}`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: args,
  });

  expect((await toolResult(res)).is_error).toBe(false);
}

test("while the builder works, the task's Overview says so and leads to it", async ({ page, project, api }) => {
  const workflow = await api.compose<{ nodes: Node[] }>("ai_review");

  // The fake builder keeps working.
  for (const n of workflow.nodes.filter((n) => n.type === "start_session" && n.role === "builder")) n.prompt = "work Read notes.txt";
  await api.call("PUT", `/projects/${project.id}/workflow`, workflow);
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Keep at it" });

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const start = page.getByRole("button", { name: "Start", exact: true }).filter({ visible: true });
  await start.click();
  const dialog = page.getByRole("dialog", { name: /Start/ });
  // An optional field doesn't bring up a phone's keyboard; on a desktop it takes the cursor.
  const extra = dialog.getByRole("textbox");

  if (isPhone(page)) await expect(extra).not.toBeFocused();
  else await expect(extra).toBeFocused();
  await dialog.getByRole("button", { name: "Start", exact: true }).click();

  const working = page.getByRole("list", { name: "Working now" });
  await expect(working).toContainText("Builder is working", { timeout: 20_000 });
  await working.getByRole("link").first().click();
  await expect(page).toHaveURL(/\/sessions\//);
});

test("a task whose branch changes nothing says so where you decide", async ({ page, project, api }) => {
  await api.call("POST", `/library?project=${project.id}`, {
    name: "code-reviewer",
    description: "Reviews changes",
    harness: "claude",
    access: "read_only",
    instructions: "Review the changes.",
    subagents: [],
  });
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("ai_review"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Nothing to do" });

  const state = async () => {
    const t = await api.call<{ state: string; stage: string | null }>("GET", `/tasks/${task.id}`);

    return t.stage ? `${t.state}:${t.stage}` : t.state;
  };

  // The builder (the fake one only answers) changes nothing; the reviewer approves.
  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  await expect.poll(state, { timeout: 20_000 }).toBe("review:ai");
  const sessions = () => api.call<Session[]>("GET", `/tasks/${task.id}/sessions`);
  await expect.poll(async () => (await sessions()).some((s) => s.role === "reviewer" && s.state !== "exited")).toBe(true);
  const reviewer = (await sessions()).filter((s) => s.role === "reviewer").sort((a, b) => b.number - a.number)[0]!;
  await asAgent(page, reviewer, "press_task_button", { button: "approve" });
  await expect.poll(state).toBe("review:yours");

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const note = page.getByRole("note").filter({ hasText: "The branch changes nothing yet" });
  await expect(note).toBeVisible();
  // Accept leads to Done here already: no second way there.
  await expect(note.getByRole("button", { name: "Move to Done" })).toHaveCount(0);
  const toolbar = page.getByRole("toolbar", { name: "Task actions" });

  // A phone's bottom is the task's buttons: the app's tabs step aside while they are there.
  if (isPhone(page)) await expect(page.getByRole("navigation", { name: "Applications" })).toBeHidden();
  await (isPhone(page) ? toolbar.last() : toolbar.first()).getByRole("button", { name: "Accept", exact: true }).click();
  await expect(page.getByRole("dialog", { name: /Accept/ })).toContainText("The branch changes nothing yet");
  await page.getByRole("dialog", { name: /Accept/ }).getByRole("button", { name: "Cancel" }).click();

  // The card says it too.
  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByText("No changes on the branch").filter({ visible: true })).toBeVisible();

});

test("at Plan review an empty branch is expected: nothing says the branch changes nothing", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Plan only" });

  // The fake planner answers at once and the plan goes to review, before anything is built.
  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state, { timeout: 20_000 }).toBe("plan_review");

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const toolbar = page.getByRole("toolbar", { name: "Task actions" });
  const approve = (isPhone(page) ? toolbar.last() : toolbar.first()).getByRole("button", { name: "Approve plan" });
  await expect(approve).toBeVisible();
  // The Overview starts with what is yours to do, and where.
  const step = page.getByRole("status", { name: "Your step" });
  await expect(step).toContainText(/Read the plan below, then choose “Request changes” or “Approve plan”|Read the plan below, then choose “Approve plan”/);
  await expect(step).toContainText(isPhone(page) ? "at the bottom" : "at the top");
  await shot("task-your-step");
  await expect(page.getByText("The branch changes nothing yet")).toHaveCount(0);
  await approve.click();
  const dialog = page.getByRole("dialog", { name: /Approve plan/ });
  await expect(dialog).toBeVisible();
  await expect(dialog).not.toContainText("changes nothing");
});

test("with nothing on the branch, Accept offers to finish without the committer, and so does the card", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("ai_review", "pull_request"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Changed nothing" });

  const state = async () => {
    const t = await api.call<{ state: string; stage: string | null }>("GET", `/tasks/${task.id}`);

    return t.stage ? `${t.state}:${t.stage}` : t.state;
  };

  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  await expect.poll(state, { timeout: 20_000 }).toBe("review:ai");
  const sessions = () => api.call<Session[]>("GET", `/tasks/${task.id}/sessions`);
  await expect.poll(async () => (await sessions()).some((s) => s.role === "reviewer" && s.state !== "exited")).toBe(true);
  const reviewer = (await sessions()).filter((s) => s.role === "reviewer").sort((a, b) => b.number - a.number)[0]!;
  await asAgent(page, reviewer, "press_task_button", { button: "approve" });
  await expect.poll(state).toBe("review:yours");

  // The card: nothing to commit, and Done a click away.
  await page.goto(`/p/${project.id}/board`);
  const card = turnView(page).getByRole("listitem").filter({ hasText: "Changed nothing" }).first();
  await expect(card).toContainText("No changes on the branch: nothing to commit.");
  await expect(card.getByRole("button", { name: "Move to Done" })).toBeVisible();

  // Accept says the committer would find nothing, and finishes without it instead.
  await card.getByRole("button", { name: "Accept", exact: true }).click();
  const dialog = turnView(page).getByRole("dialog", { name: /Accept/ });
  await expect(dialog).toContainText("To finish it without them, move it to Done instead.");
  await dialog.getByRole("button", { name: "Move to Done instead" }).click();
  await expect(dialog).toBeHidden();
  await expect.poll(state).toBe("done");
});
