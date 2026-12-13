import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { choose, expect, isPhone, openLane, test, toolResult, turnView, type ToolArgs, workflowTool } from "./fixtures";

/** Pans the workflow canvas down until `target` is on screen (clicks can't scroll it there). */
async function panTo(page: Page, target: Locator) {
  const height = page.viewportSize()!.height;

  for (let i = 0; i < 30; i++) {
    const box = await target.boundingBox();

    if (box && box.y > 160 && box.y + box.height < height - 80) return;
    await page.mouse.move(600, 500);
    await page.mouse.wheel(0, box && box.y < 160 ? -200 : 200);
    await page.waitForTimeout(60);
  }
}

interface Board {
  workflow: { name: string; states: { id: string; name: string }[] };
}

test("add a state and save the workflow", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.locator(".react-flow__node-lane", { hasText: "Backlog" })).toBeVisible();
  await expect(page.locator(".react-flow__node-step", { hasText: "Approve plan" })).toBeVisible();

  await page.getByRole("button", { name: "Add column" }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.locator("#state-name")).toBeFocused();
  await inspector.locator("#state-name").fill("Testing");
  await expect(page.locator(".react-flow__node-lane", { hasText: "Testing" })).toBeVisible();
  await shot("workflow-new-state");
  await inspector.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();

  const board = await api.call<Board>("GET", `/projects/${project.id}/board`);
  expect(board.workflow.name).toBe("Plan → Build → Review");
  expect(board.workflow.states.map((s) => s.name)).toContain("Testing");
});

test("a state's settings say what happens there; its name and place change there", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  // The canvas is the editor: no other view.
  await expect(page.getByRole("button", { name: "Columns", exact: true })).toHaveCount(0);

  // The Plan block's review: its block, and its buttons with where they lead.
  let here = (await openLane(page, "Plan review")).getByRole("region", { name: "What happens here" });
  await expect(here.getByTitle("The block Plan")).toBeVisible();
  await expect(here.getByRole("list", { name: "Buttons" })).toContainText("Approve plan");
  await expect(here.getByRole("list", { name: "Buttons" })).toContainText("Building");
  await shot("workflow-state-summary");

  // Its agents in words: when each starts, and that the planner is the builder.
  here = (await openLane(page, "Building")).getByRole("region", { name: "What happens here" });
  const agents = here.getByRole("list", { name: "Agents" }).getByRole("listitem");
  await expect(agents).toHaveCount(2);
  await expect(agents.first()).toContainText("Arrives from");
  await expect(agents.first()).toContainText("The same agent as in Planning");
  await expect(agents.first()).toContainText("Claude Code");
  // One opens its step: the agent and its first prompt.
  await agents.first().getByRole("button").click();
  await expect(page.getByRole("complementary", { name: "Settings" }).getByLabel("Agent", { exact: true })).toContainText("Claude");

  // Rename, add and reorder.
  await (await openLane(page, "Building")).getByLabel("Name").fill("Doing");
  await page.getByRole("button", { name: "Add column" }).first().click();
  const added = page.getByRole("complementary", { name: "Settings" });
  await expect(added.getByLabel("Name")).toBeFocused();
  await page.keyboard.type("Testing");
  await added.getByRole("button", { name: "Earlier" }).click();
  await added.getByRole("button", { name: "Later" }).click();

  // More options opens inside the screen, wherever the button is.
  await page.getByRole("button", { name: "More options" }).click();
  const more = await page.getByRole("dialog", { name: "More options" }).boundingBox();
  expect(more!.x).toBeGreaterThanOrEqual(0);
  expect(more!.x + more!.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  await page.keyboard.press("Escape");

  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const wf = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  // A new state comes before Done.
  expect(wf.states.map((s) => s.name)).toEqual(["Backlog", "Planning", "Plan review", "Doing", "Code review", "Testing", "Done"]);
});

test("each state holds its own work: buttons move, arrivals start the work", async ({ page, project, api, shot }) => {
  test.skip(isPhone(page), "the canvas is for wide screens");
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  const step = (text: string | RegExp) => page.locator(".react-flow__node-step", { hasText: text });
  // Building starts differently after the plan and after a person's review.
  await expect(step("Arrives from Plan review")).toHaveCount(2); // Planning (revision) and Building
  await expect(step("Arrives from Code review")).toHaveCount(1);
  await expect(step("Approve plan")).toContainText("→ Building");

  // The button lights up what it starts in Building.
  await step("Approve plan").click();
  const related = page.locator(".react-flow__node-step [data-related]");
  await expect(related).toHaveCount(1);
  await expect(related).toContainText("Arrives from Plan review");
  await shot("workflow-arrival");

  // An agent step is joined to what its agent's outcome triggers: the planner
  // (started, or asked to revise) to "plan ready", the builder to its being done.
  await expect(page.locator(".react-flow__edge-outcome")).toHaveCount(4);

  // The arrival says where it waits for tasks from (Building is further down: pan there).
  await page.mouse.move(600, 500);
  await page.mouse.wheel(0, 400);
  await related.click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  const from = inspector.getByRole("group", { name: "Only when the task comes from" });
  await expect(from.getByRole("checkbox", { name: "Plan review" })).toBeChecked();
  await expect(from.getByRole("checkbox", { name: "Backlog" })).not.toBeChecked();
  await from.getByRole("checkbox", { name: "Backlog" }).check();
  // Named in board order.
  await expect(step("Arrives from Backlog or Plan review")).toHaveCount(1);

  // A click beside the nodes, inside a state, deselects.
  const box = (await page.locator(".react-flow__node-lane", { hasText: "Plan review" }).boundingBox())!;
  await page.mouse.click(box.x + 700, box.y + 30); // right of its header
  await expect(inspector).toBeHidden();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
});

test("the editor shows a column's stages: their order, a band each, and what runs in them", async ({ page, project, api, shot }) => {
  test.skip(isPhone(page), "the canvas is for wide screens");
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("ai_review", "pull_request"));
  await page.goto(`/p/${project.id}/workflow`);
  // The column's stages in order, in its box's header.
  const flow = page.getByRole("list", { name: "Stages of Pull request" });
  await expect(flow.getByRole("button")).toHaveText(["1Committing", "2Check commits", "3Open", "4Comments"]);
  // Each stage has a band holding its chains; the whole column's chains stay above.
  const band = page.getByRole("group", { name: "Stage Check commits" });
  await expect(band).toHaveCount(1);
  const inBand = page.locator('.react-flow__node-step [data-stage="commits"]');
  await expect(inBand.filter({ hasText: "Push" })).toHaveCount(1);
  await expect(page.locator(".react-flow__node-step", { hasText: "→ Open" }).filter({ hasText: "Stays in Pull request" })).toHaveCount(2); // Push, Only reply
  await expect(page.locator(".react-flow__node-step", { hasText: "Arrives in Open from Pull request · Check commits" })).toBeVisible();
  await expect(page.locator('.react-flow__node-step:has-text("Merged") [data-stage]')).toHaveCount(0);
  await shot("workflow-stages");

  // A stage's pill highlights what runs in it (the box is further down: pan there).
  await panTo(page, flow);
  await flow.getByRole("button", { name: /Check commits/ }).click();
  await expect(flow.getByRole("button", { name: /Check commits/ })).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator('.react-flow__node-step [data-stage="committing"]').first()).toHaveClass(/opacity-35/);
  await expect(inBand.first()).not.toHaveClass(/opacity-35/);

  // Adding in a band adds a trigger for that stage.
  await panTo(page, band.getByRole("button", { name: "Add a trigger to Check commits" }));
  await band.getByRole("button", { name: "Add a trigger to Check commits" }).click();
  const menu = page.getByRole("menu");
  await expect(menu).toContainText("When, in this stage");
  await expect(menu).not.toContainText("Send a prompt");
  await menu.getByRole("menuitem", { name: "Button" }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.getByRole("group", { name: "Only in the stages" }).getByRole("checkbox", { name: "Check commits" })).toBeChecked();
});

test("a button's agent settings can be changed for one task", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Try another model" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  await page.getByRole("button", { name: "Start planning", exact: true }).first().click();
  const dialog = page.getByRole("dialog", { name: "Start planning" });
  // The workflow's settings are the defaults.
  await expect(dialog.getByText("Starts Claude Code")).toBeVisible();
  await dialog.getByRole("button", { name: "Change" }).click();
  await expect(dialog.getByLabel("Harness")).toHaveText("Claude Code");
  await dialog.locator("#bd-model").click();
  await page.getByRole("dialog", { name: "Choose a model" }).getByRole("button", { name: /^Haiku(?! \d)/ }).click();
  await choose(dialog.getByLabel("Mode", { exact: true }), /^Plan/);
  await shot("button-agent-override");
  await dialog.getByRole("button", { name: "Start planning", exact: true }).click();
  await expect(dialog).toBeHidden();

  const sessions = () =>
    api.call<{ model: string | null; permission_mode: string | null; state: string }[]>("GET", `/tasks/${task.id}/sessions`);

  await expect.poll(async () => (await sessions()).length).toBe(1);
  const [session] = await sessions();
  expect(session!.model).toBe("haiku");
  await expect.poll(async () => (await sessions())[0]!.permission_mode).toBe("plan");

  // The workflow itself is unchanged.
  const workflow = await api.call<{ nodes: { type: string; state: string; model?: string; mode?: string }[] }>(
    "GET",
    `/projects/${project.id}/workflow`,
  );

  const start = workflow.nodes.find((n) => n.type === "start_session" && n.state === "planning")!;
  expect([start.model, start.mode]).toEqual([undefined, undefined]);
});

test("build ⇄ review: rounds, comments that follow the code, and the round limit", async ({ page, project, api, shot }) => {
  type Node = { id: string; type: string; limit?: number };

  type Session = { id: string; number: number; state: string; role: string | null; agent: string | null };

  await api.call("POST", `/library?project=${project.id}`, {
    name: "code-reviewer",
    description: "Reviews changes",
    harness: "claude",
    access: "read_only",
    instructions: "Review the changes.",
    subagents: [],
  });
  const workflow = await api.compose<{ name: string; nodes: Node[] }>("ai_review");

  // Two rounds are enough to see the limit.
  for (const node of workflow.nodes.filter((n) => n.type === "record_round" && n.limit)) node.limit = 2;
  await api.call("PUT", `/projects/${project.id}/workflow`, workflow);
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Add div" });

  // Where the task is: its column, and its stage there.
  const state = async () => {
    const t = await api.call<{ state: string; stage: string | null }>("GET", `/tasks/${task.id}`);

    return t.stage ? `${t.state}:${t.stage}` : t.state;
  };

  const sessions = () => api.call<Session[]>("GET", `/tasks/${task.id}/sessions`);

  const newest = async (role: string) =>
    (await sessions()).filter((s) => s.role === role).sort((a, b) => b.number - a.number)[0]!;

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Start", exact: true }).first().click();
  await page.getByRole("dialog", { name: "Start" }).getByRole("button", { name: "Start", exact: true }).click();

  // The fake builder answers and stops: the reviewer starts as the library's code reviewer.
  await expect.poll(state, { timeout: 20_000 }).toBe("review:ai");
  // The reviewer starts right after the move, with AI review's own work.
  await expect.poll(async () => (await sessions()).some((s) => s.role === "reviewer")).toBe(true);
  const first = await newest("reviewer");
  expect(first.agent).toBe("code-reviewer");
  const worktree = (await api.call<{ worktree_id: string }>("GET", `/tasks/${task.id}`)).worktree_id;
  const path = (await api.call<{ id: string; path: string }[]>("GET", `/projects/${project.id}/worktrees`)).find((w) => w.id === worktree)!.path;
  writeFileSync(join(path, "calc.py"), "def div(a, b):\n    return a / b\n");

  // Acts as the reviewer would, through Stithy's tools with its token.
  const asAgent = async (session: Session, tool: string, args: ToolArgs, refused = false) => {
    // The fake Claude writes it once its terminal is up, a moment after the session is listed.
    const file = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);
    await expect.poll(() => existsSync(file)).toBe(true);
    const launch = JSON.parse(readFileSync(file, "utf8"));

    const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${tool}`, {
      headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
      data: args,
    });

    const out = await toolResult(res);
    expect(out.is_error, out.text).toBe(refused);

    return out;
  };

  await asAgent(first, "add_review_comment", { path: "calc.py", line: 2, body: "Handle `b == 0`:\n\n- raise **ValueError**" });
  await asAgent(first, "press_task_button", { button: "request_changes", input: "Division by zero isn't handled." });
  await expect.poll(state).not.toBe("review:ai");

  // Until the review ends, the board shows the round (the fake builder may already be done).
  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByText("Review 1/2").filter({ visible: true })).toBeVisible();
  await shot("review-board-badge");

  // A real builder takes a while before it answers: past the slack in which a round's snapshot may
  // follow its moment (SNAPSHOT_SLACK, 2 s), and in a later second, so the round's code and thread
  // then are what the reviewer saw, not the fix.
  await page.waitForTimeout(3_000);

  // The builder answers the comment's thread; closing it is the reviewer's.
  const [thread] = await api.call<{ id: string }[]>("GET", `/projects/${project.id}/worktrees/${worktree}/comments`);
  const builder = await newest("builder");
  await asAgent(builder, "reply_to_review_comment", { id: thread!.id, kind: "fixed", body: "Returns 0 for `b == 0` now." });
  expect((await asAgent(builder, "resolve_review_comment", { id: thread!.id }, true)).text).toContain("only the reviewer");

  // A line above it first: the comment moves along with its code (to line 3).
  const comments = () => api.call<{ line: number }[]>("GET", `/projects/${project.id}/worktrees/${worktree}/comments`);
  writeFileSync(join(path, "calc.py"), "# Arithmetic.\ndef div(a, b):\n    return a / b\n");
  await expect.poll(async () => (await comments())[0]!.line).toBe(3);
  // The builder changes the commented line; the same reviewer looks again.
  writeFileSync(join(path, "calc.py"), "# Arithmetic.\ndef div(a, b):\n    return a / b if b else 0\n");
  // Its lines changed: the comment is marked (before the round view below looks for it).
  await expect.poll(async () => (await api.call<{ code_changed_at: number | null }[]>("GET", `/projects/${project.id}/worktrees/${worktree}/comments`))[0]!.code_changed_at).not.toBeNull();
  await expect.poll(state, { timeout: 20_000 }).toBe("review:ai");
  expect((await newest("reviewer")).id).toBe(first.id);
  expect((await sessions()).find((s) => s.id === first.id)!.state).not.toBe("exited");
  // The verdict is the reviewer's: the task shows a person no buttons meanwhile.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await expect(page.getByText("Add div", { exact: true }).filter({ visible: true }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Request changes" })).toHaveCount(0);
  // Its reviewer runs: nothing to tell.
  await expect(page.getByRole("status").filter({ hasText: "This step is for the agents" })).toHaveCount(0);
  // Not approved while its thread is open; it resolves it and asks for more.
  expect((await asAgent(first, "press_task_button", { button: "approve" }, true)).text).toContain("still open");
  await asAgent(first, "resolve_review_comment", { id: thread!.id });
  await asAgent(first, "press_task_button", { button: "request_changes", input: "Still no tests." });

  // Round 2 of 2: a person takes over.
  await expect.poll(state).toBe("review:yours");
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  // Now it's the person's: their own buttons.
  await expect(page.getByRole("button", { name: "Accept", exact: true }).filter({ visible: true })).toBeVisible();

  // Each round is a step in the task's timeline: a column, or a tab on narrow screens.
  const openEntry = async (title: RegExp) => {
    if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
    await page.getByRole("navigation", { name: "Timeline" }).getByRole("button", { name: title }).click();
  };

  await openEntry(/AI review round 2( of \d+)?: changes asked, handed to you/);
  const rounds = page.getByRole("list", { name: "Review 1" });
  await expect(rounds).toContainText("Round 2 of 2");
  await expect(rounds).toContainText("Round limit reached: a person took over");
  await page.getByRole("button", { name: /^Back to/ }).click();
  await openEntry(/AI review round 1( of \d+)?: changes asked/);
  await expect(rounds).toContainText("Round 1 of 2");
  // The reviewer by its agent's number, which isn't the round's.
  await expect(rounds).toContainText(/by agent #\d+/);
  await expect(rounds).not.toContainText("Reviewer #");
  await expect(rounds).not.toContainText("Round 2 of 2");
  await expect(rounds).not.toContainText("Round limit reached");
  // The round, the code it looked at and the reviewer's conversation: one tab each.
  const roundTab = (name: string) => page.getByRole("tablist", { name: "Round views" }).getByRole("tab", { name });
  await expect(roundTab("Review")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("region", { name: "The code then" })).toHaveCount(0);
  await roundTab("Code then").click();
  await expect(rounds).toBeHidden();
  // The code as the reviewer saw it, though the builder changed it since.
  const codeThen = page.getByRole("region", { name: "The code then" });
  await expect(codeThen).toContainText("changed since");
  await expect(codeThen.getByRole("list", { name: "Files then" })).toContainText("calc.py");
  await expect(codeThen.locator("table")).toContainText("return a / b");
  await expect(codeThen.locator("table")).not.toContainText("if b else 0");
  // Its comment in the code of then, where its line was then (2), and when its code changed after.
  await expect(codeThen).not.toContainText("on lines not shown in the diff");
  // (The builder here leaves its fix uncommitted, so no commit is named.)
  await expect(codeThen).toContainText("· code changed later at");
  // Said once: no list besides the threads.
  await expect(codeThen.getByRole("list", { name: "What became of the comments" })).toHaveCount(0);
  await shot("review-round-then");
  // Then against now: what the builder changed since.
  await codeThen.getByRole("group", { name: "Which code" }).getByRole("button", { name: "Since then" }).click();
  await expect(codeThen).toContainText("What changed from");
  await expect(codeThen.locator("table")).toContainText("if b else 0");
  await shot("review-round-since");
  await codeThen.getByRole("group", { name: "Which code" }).getByRole("button", { name: "Then", exact: true }).click();
  await expect(codeThen.locator("table")).not.toContainText("if b else 0");
  // In the code then too: the thread as it stood, the answer greyed out.
  const thenCard = codeThen.getByRole("list", { name: "Replies" });
  await expect(thenCard.getByText("later", { exact: true })).toBeVisible();
  await expect(codeThen).toContainText(/resolved later by Reviewer \(agent #\d+\)/);
  await roundTab("Conversation").click();
  await expect(page.getByRole("region", { name: "The conversation then" })).toBeVisible();
  await shot("review-round-conversation");
  await roundTab("Review").click();
  const comment = rounds.getByRole("list", { name: "Line comments" });
  await expect(comment).toContainText("calc.py:3");
  // The builder's answer and the reviewer's resolving came after this round: shown, greyed out as later.
  await expect(comment).toContainText("Resolved later");
  await expect(comment).toContainText("Fixed:");
  await expect(comment).toContainText("Returns 0 for `b == 0` now.");
  await expect(comment.getByText("later", { exact: true })).toBeVisible();
  await expect(comment).not.toContainText("answered: Fixed");
  // The comment as Markdown, under its code as it was then, highlighted.
  await expect(comment.locator("code", { hasText: "b == 0" })).toBeVisible();
  await expect(comment.locator("strong", { hasText: "ValueError" })).toBeVisible();
  await expect(comment.locator(".hljs-keyword", { hasText: "return" })).toBeVisible();
  await expect(rounds).toContainText("Division by zero isn't handled.");
  await shot("review-rounds");

  // Its code opens as it was when the comment was written, at the comment (line 2 then).
  await comment.getByRole("button", { name: "calc.py:3", exact: true }).click();
  const then = page.getByRole("dialog", { name: "calc.py in round 1" });
  await expect(then).toContainText("as it was when the comment was written");
  await expect(then.locator("tr[data-selected]")).toContainText("return a / b");
  await expect(then).not.toContainText("if b else 0");
  await expect(then.locator("strong", { hasText: "ValueError" })).toBeVisible();
  await shot("review-comment-then");
  await then.getByRole("button", { name: "Show the current code" }).click();
  await expect(page.getByRole("group", { name: "Compare" })).toBeVisible();

  if (isPhone(page)) await page.getByRole("navigation", { name: "Changed files" }).getByRole("button", { name: /calc\.py/ }).click();
  await expect(page.getByText(/^Reviewer \(agent #\d+\)$/).first()).toBeVisible();
  await expect(page.getByText(/^· Resolved by Reviewer \(agent #\d+\)$/).first()).toBeVisible();
});

test("an AI review with no agent running says how to go on", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("ai_review"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Stuck review" });

  // Moved straight to Review: its AI review is the agents' step, but no reviewer started (it does after Building).
  await api.call("POST", `/tasks/${task.id}/move`, { state: "review" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const stuck = page.getByRole("status").filter({ hasText: "This step is for the agents" });
  await expect(stuck).toBeVisible();
  await expect(stuck).toContainText("Resume one from Sessions, or move the task on");
  await expect(page.getByRole("button", { name: "Approve", exact: true })).toHaveCount(0);
});

test("a new workflow from blocks: planning, an AI review and a pull request", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.locator(".react-flow__node-lane", { hasText: "Backlog" })).toBeVisible();
  await page.getByRole("button", { name: "New workflow" }).click();
  const dialog = page.getByRole("dialog", { name: "New workflow" });
  const name = dialog.getByTestId("composed-name");
  const block = (label: string) => dialog.getByRole("checkbox", { name: label, exact: true });
  // Your review alone to begin with; with nothing ticked it's a plain board.
  await expect(name).toHaveText("Build → Review");
  await block("Your review").uncheck();
  await expect(name).toHaveText("Simple kanban");
  await expect(dialog.getByLabel("Agents run in")).toBeHidden();
  await block("Plan").check();
  await expect(name).toHaveText("Plan → Build");
  // A pull request brings your review with it.
  await block("Pull request").check();
  await expect(block("Your review")).toBeChecked();
  await expect(block("Your review")).toBeDisabled();
  await expect(dialog.getByText("Always with a pull request: you accept the work before it is pushed.")).toBeVisible();
  await expect(name).toHaveText("Plan → Build → Review → Pull request");
  await block("AI review").check();
  await expect(name).toHaveText("Plan → Build ⇄ Review → Pull request");
  await expect(dialog.getByRole("list", { name: "Columns" }).getByRole("listitem")).toHaveCount(7);
  await shot("workflow-new-from-blocks");
  await dialog.getByRole("button", { name: "Add workflow" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("tablist", { name: "Workflows" }).getByRole("tab", { selected: true })).toContainText(
    "Plan → Build ⇄ Review → Pull request",
  );

  const all = await api.call<{ workflow: Board["workflow"] }[]>("GET", `/projects/${project.id}/workflows`);
  const added = all.find((w) => w.workflow.name === "Plan → Build ⇄ Review → Pull request")!;
  expect(added.workflow.states.map((s) => s.id)).toEqual([
    "backlog",
    "planning",
    "plan_review",
    "building",
    "review",
    "pull_request",
    "done",
  ]);
});

interface Wf {
  name: string;
  states: { id: string; name: string }[];
  nodes: { id: string; state: string; type: string; to?: string; label?: string }[];
}

test("a pull request block goes after the review of an existing workflow", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.locator(".react-flow__node-lane", { hasText: "Code review" })).toBeVisible();
  // The graph's "+" on each connection says which two steps it goes between.
  const between = await page.getByRole("button", { name: /^Add a step between “.+” and “.+”/ }).evaluateAll((all) => all.map((b) => b.getAttribute("aria-label")));
  expect(between.length).toBeGreaterThan(5);
  expect(new Set(between).size).toBe(between.length);

  // Faint, not hidden: it's found and pressed without hovering the line first.
  if (!isPhone(page)) {
    await page.getByRole("button", { name: between[0]! }).click();
    await expect(page.getByRole("menu").first()).toBeVisible();
    await page.keyboard.press("Escape");
  }

  await workflowTool(page, "Add block");
  const dialog = page.getByRole("dialog", { name: "Add a block" });
  await dialog.getByRole("radio", { name: /^Pull request/ }).click();
  await expect(dialog.getByLabel("After column")).toHaveText("Code review");
  await dialog.getByRole("button", { name: "Add Pull request" }).click();
  await expect(dialog).toBeHidden();
  // Everything was wired: nothing to check.
  await expect(page.getByRole("region", { name: "Things to check" })).toBeHidden();
  await expect(page.locator(".react-flow__node-lane", { hasText: "Pull request" })).toBeVisible();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();

  const wf = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  expect(wf.states.map((s) => s.id)).toEqual(["backlog", "planning", "plan_review", "building", "code_review", "pull_request", "done"]);
  const accept = wf.nodes.find((n) => n.state === "code_review" && n.label === "Accept")!;
  const moves = wf.nodes.filter((n) => n.state === "code_review" && n.type === "move_to").map((n) => n.to);
  expect(accept).toBeTruthy();
  expect(moves).toContain("pull_request");
  expect(moves).not.toContain("done");

  // With its pull request, the workflow isn't offered a second one.
  await workflowTool(page, "Add block");
  await expect(dialog.getByRole("radio", { name: /^Pull request/ })).toBeDisabled();
  await expect(dialog.getByRole("radio", { name: /^Pull request/ })).toContainText("has its pull request already");
  await expect(dialog.getByRole("radio", { checked: true })).not.toContainText("Pull request");
});

test("deleting the planning columns reconnects what led into them", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  const inspector = page.getByRole("complementary", { name: "Settings" });

  for (const name of ["Plan review", "Planning"]) {
    const settings = page.locator(".react-flow__node-lane", { hasText: name }).getByTitle("State settings");

    // A phone shows the graph at a readable size, so only part of it: the lane may be out of sight.
    if (isPhone(page)) await settings.dispatchEvent("click");
    else await settings.click();

    await inspector.getByRole("button", { name: "Delete state" }).click();
    // The last column of the Plan block goes with the block.
    const ask = inspector.getByRole("group", { name: new RegExp(`^Delete the state “${name}”`) });
    await expect(ask).toBeVisible();
    // It says what it reconnects before anything changes.
    await expect(ask.getByText(/moves to Building instead of/)).toBeVisible();

    if (name === "Planning") await expect(ask.getByText(/no agent starts for this work any more/)).toBeVisible();
    await ask.getByRole("button", { name: "Delete it" }).click();
    await expect(page.locator(".react-flow__node-lane", { hasText: name })).toBeHidden();
  }

  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const wf = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  expect(wf.states.map((s) => s.id)).toEqual(["backlog", "building", "code_review", "done"]);
  const moves = wf.nodes.filter((n) => n.state === "backlog" && n.type === "move_to").map((n) => n.to);
  expect(moves).toContain("building");
});

test("a block in a hand-made workflow marks what to check, and the assistant can fix it", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.locator(".react-flow__node-lane", { hasText: "In progress" })).toBeVisible();
  await workflowTool(page, "Add block");
  const dialog = page.getByRole("dialog", { name: "Add a block" });
  await dialog.getByRole("radio", { name: /^Your review/ }).click();
  await choose(dialog.getByLabel("After column"), "In progress");
  await dialog.getByRole("button", { name: "Add Your review" }).click();
  await expect(dialog).toBeHidden();

  // The simple kanban has no buttons and no agents: the block says what it couldn't wire.
  const check = page.getByRole("region", { name: "Things to check" });
  await expect(check).toContainText("3 things to check after adding Your review");
  await expect(check.getByRole("listitem")).toHaveCount(3);

  if (!isPhone(page)) await expect(page.locator(".react-flow [data-check]").first()).toBeVisible();
  await shot("workflow-block-issues");

  // An issue selects its column; changing it clears the issue.
  await check.getByRole("button", { name: /Nothing in In progress moves tasks on/ }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.locator("#state-name")).toHaveValue("In progress");
  await inspector.locator("#state-name").fill("Working");
  await expect(check).toContainText("2 things to check");
  await inspector.getByRole("button", { name: "Close" }).click();

  // The board assistant gets the issues and the draft.
  await check.getByRole("button", { name: "Fix with the assistant" }).click();
  await expect(check).toContainText("The assistant is on it");
  const view = await api.call<{ session: { id: string } }>("GET", `/projects/${project.id}/assistant`);
  const launchFile = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${view.session.id}.json`);
  // As a chat its prompt comes after its start.
  await expect.poll(() => existsSync(launchFile) && readFileSync(launchFile, "utf8").includes("couldn't be wired"), { timeout: 20_000 }).toBe(true);
  // SAFETY: the fake Claude writes its launch (args, environment, the prompt it got) to this file.
  const launch = JSON.parse(readFileSync(launchFile, "utf8")) as { prompt: string; env: { STITHY_AGENT_URL: string; STITHY_HOOK_TOKEN: string } };
  const prompt = launch.prompt;
  expect(prompt).toContain("couldn't be wired");
  expect(prompt).toContain("where no agent works yet");
  expect(prompt).toContain('"name":"Working"');

  // Its proposal, applied, replaces the draft.
  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/propose_workflow`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: {
      workflow: await api.call("POST", "/workflow-compose", { plan: "none", review: "yours", finish: "done" }),
      summary: "Wired the review.",
    },
  });

  expect((await toolResult(res)).is_error).toBe(false);
  const proposal = page.getByRole("region", { name: "Proposed workflow change" });
  await expect(proposal).toContainText("Wired the review");
  await proposal.getByRole("button", { name: "Apply" }).click();
  await expect(proposal).toBeHidden();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  await expect(check).toBeHidden();
  await expect(page.locator(".react-flow__node-lane", { hasText: "Code review" })).toBeVisible();
});

test("a column nothing leads into says so, and a button can lead there", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("review"));
  await page.goto(`/p/${project.id}/workflow`);

  // A new column goes before Done, after Code review: Accept still skips it.
  await page.getByRole("button", { name: "Add column" }).first().click();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("QA");
  const note = page.getByRole("complementary", { name: "Settings" }).getByRole("note");
  await expect(note).toContainText("No button or step leads here");
  // Done would have no way in left: QA gets a button on to it.
  await note.getByRole("button", { name: "Make “Accept” in Code review lead here, with a button “Done” here on to it" }).click();
  await expect(note).toHaveCount(0);
  await expect(page.getByRole("complementary", { name: "Settings" }).getByRole("list", { name: "Buttons" })).toContainText(/Done\s*Done/);
  await expect(page.getByRole("note").filter({ hasText: "No button or step leads here" })).toHaveCount(0);
  const buttons = (await openLane(page, "Code review")).getByRole("list", { name: "Buttons" });
  await expect(buttons).toContainText(/Accept\s*QA/);

  // The button opens its step, where it changes where it leads.
  await buttons.getByRole("button", { name: /^Accept/ }).click();
  const to = page.getByRole("complementary", { name: "Settings" }).getByLabel("Moves the task to");
  await expect(to).toContainText("QA");
  await choose(to, "Done");
  await expect((await openLane(page, "QA")).getByRole("note")).toBeVisible();
});

test("on the canvas a step's type and what follows it change in its settings, and every change can be undone", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  const steps = page.locator(".react-flow__node-step");
  const inspector = page.getByRole("complementary", { name: "Settings" });
  const undo = page.getByRole("button", { name: "Undo", exact: true });
  const redo = page.getByRole("button", { name: "Redo", exact: true });
  await expect(undo).toBeDisabled();

  // Typing in one field is one change.
  await steps.filter({ hasText: "Approve plan" }).first().click();
  await inspector.getByLabel("Caption").click();
  await inspector.getByLabel("Caption").press("End");
  await inspector.getByLabel("Caption").pressSequentially(" now");
  await expect(steps.filter({ hasText: "Approve plan now" })).toHaveCount(1);
  await undo.click();
  await expect(inspector.getByLabel("Caption")).toHaveValue("Approve plan");
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  await redo.click();
  await expect(inspector.getByLabel("Caption")).toHaveValue("Approve plan now");
  await undo.click();

  // "Goes on to" adds a step after an outcome; it opens, and its type can change.
  await inspector.getByRole("group", { name: "Then" }).getByRole("button", { name: /^Add (where it goes on to|a step alongside): then$/ }).click();
  await page.getByRole("menu", { name: /^Then, (also )?go on to$/ }).getByRole("menuitem", { name: "Commit everything" }).click();
  await expect(inspector.getByRole("heading", { name: "Commit everything" })).toBeVisible();
  // Only a step that can fail has "If it fails": a commit can, setting up a worktree hardly ever does.
  await expect(inspector.getByRole("group", { name: "If it fails" })).toBeVisible();
  await choose(inspector.getByLabel("Type", { exact: true }), "Set up a worktree");
  await expect(inspector.getByRole("heading", { name: "Set up a worktree" })).toBeVisible();
  await expect(inspector.getByRole("group", { name: "If it fails" })).toHaveCount(0);
  await choose(inspector.getByLabel("Type", { exact: true }), "Push the branch");
  await expect(inspector.getByRole("heading", { name: "Push the branch" })).toBeVisible();
  const count = await steps.count();

  // Deleting is at once; undo brings it back, with its connection.
  await inspector.getByRole("button", { name: "Delete the step" }).click();
  await expect(steps).toHaveCount(count - 1);
  await page.keyboard.press("ControlOrMeta+z");
  await expect(steps).toHaveCount(count);
  await expect(steps.filter({ hasText: "Push the branch" })).toHaveCount(1);
  // Undoing what added it selects what it followed: the change shows.
  await steps.filter({ hasText: "Push the branch" }).click();
  await undo.click();
  await undo.click();
  await undo.click();
  await expect(steps).toHaveCount(count - 1);
  await expect(inspector.getByRole("heading", { name: "Push the branch" })).toBeHidden();
  await expect(inspector.getByLabel("Caption")).toBeVisible();

  // Laid out by hand, Tidy up arranges it once (a phone always arranges it: no tools for it there).
  const arrange = page.getByRole("button", { name: "Arrange automatically" });

  if (isPhone(page)) await expect(arrange).toBeHidden();
  else {
    await expect(arrange).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("button", { name: "Tidy up" })).toBeHidden();
    await arrange.click();
    await expect(arrange).toHaveAttribute("aria-pressed", "false");
    await page.getByRole("button", { name: "Tidy up" }).click();
    await arrange.click();
  }

  // Discard can be undone too.
  await steps.filter({ hasText: "Approve plan" }).first().click();
  await inspector.getByLabel("Caption").fill("Approve it");
  await expect(page.getByText("Unsaved changes")).toBeVisible();
  await inspector.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  await undo.click();
  await expect(page.getByText("Unsaved changes")).toBeVisible();
});

test("a button in a state's settings opens its step, and a problem opens its node", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  await (await openLane(page, "Backlog")).getByRole("list", { name: "Buttons" }).getByRole("button", { name: /^Start planning/ }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.getByLabel("Caption")).toHaveValue("Start planning");

  // Without a caption it can't be saved; the problem says where, and opens it.
  await inspector.getByLabel("Caption").fill("");
  await inspector.getByRole("button", { name: "Close" }).click();
  const problem = page.getByRole("list", { name: "Problems" }).getByRole("button", { name: /a button needs a caption/ });
  await problem.click();
  await expect(inspector.getByLabel("Caption")).toHaveValue("");
});

test("a new agent step waits for its turn, Set the stage needs stages, and the phone's tools fit one row", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);

  // The tools are one row, on a phone too (Save to library is in "…" there).
  const column = await page.getByRole("button", { name: "Add column" }).boundingBox();
  const more = await page.getByRole("button", { name: "More options" }).boundingBox();
  expect(Math.abs((column?.y ?? 0) - (more?.y ?? 100))).toBeLessThan(12);

  if (isPhone(page)) return;
  await page.getByRole("button", { name: "Add a trigger to Backlog" }).click();
  await page.getByRole("menu").getByRole("menuitem", { name: "Button" }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  // A new button's caption is ready to type over.
  await expect(inspector.getByLabel("Caption")).toBeFocused();
  await page.keyboard.type("Go");

  await inspector.getByRole("button", { name: "Add where it goes on to: then" }).click();
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: "Set the stage" })).toBeDisabled();
  await menu.getByRole("menuitem", { name: "Start an agent" }).click();
  await expect(inspector.getByRole("checkbox", { name: /Go on when its turn ends/ })).toBeChecked();
  await expect(inspector).toContainText("{{output}} once it has finished");
});

test("deleting a step in the middle of a chain joins what came before it to what came after", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  const steps = page.locator(".react-flow__node-step");
  const inspector = page.getByRole("complementary", { name: "Settings" });

  // Approve plan → Commit everything → Push the branch.
  await steps.filter({ hasText: "Approve plan" }).first().click();
  await inspector.getByRole("group", { name: "Then" }).getByRole("button", { name: /^Add (where it goes on to|a step alongside): then$/ }).click();
  await page.getByRole("menu", { name: /^Then, (also )?go on to$/ }).getByRole("menuitem", { name: "Commit everything" }).click();
  await expect(inspector.getByRole("heading", { name: "Commit everything" })).toBeVisible();
  await inspector.getByRole("group", { name: "Then" }).getByRole("button", { name: /^Add (where it goes on to|a step alongside): then$/ }).click();
  await page.getByRole("menu", { name: /^Then, (also )?go on to$/ }).getByRole("menuitem", { name: "Push the branch" }).click();
  await expect(inspector.getByRole("heading", { name: "Push the branch" })).toBeVisible();

  // The middle one goes: Approve plan then goes on to Push the branch, which isn't left unconnected.
  await steps.filter({ hasText: "Commit everything" }).first().click();
  await inspector.getByRole("button", { name: "Delete the step" }).click();
  await expect(steps.filter({ hasText: "Commit everything" })).toHaveCount(0);
  await steps.filter({ hasText: "Approve plan" }).first().click();
  await expect(inspector.getByRole("group", { name: "Then" }).getByRole("button", { name: "Push the branch", exact: true })).toBeVisible();
  await expect(steps.filter({ hasText: "Push the branch" }).getByText("not connected")).toHaveCount(0);
});

test("a column before Done in a pull-request workflow: the merge can lead there, and on to Done by a button", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("review", "pull_request"));
  await page.goto(`/p/${project.id}/workflow`);
  await page.getByRole("button", { name: "Add column" }).first().click();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("Deploy");
  const note = page.getByRole("complementary", { name: "Settings" }).getByRole("note");
  await expect(note).toContainText("No button or step leads here");
  // Nothing is pressed into Done there: the merge moves tasks, and it is offered.
  await note.getByRole("button", { name: /^Make “.+” in Pull request lead here, with a button “Done” here on to it$/ }).click();
  await expect(note).toHaveCount(0);
  await expect(page.getByRole("note").filter({ hasText: "No button or step leads here" })).toHaveCount(0);
});
