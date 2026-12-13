import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { choose, expect, isPhone, test, toolResult, turnView, type ToolArgs } from "./fixtures";

interface Session {
  id: string;
  number: number;
  role: string | null;
  task_id: string | null;
  state: string;
}

interface Workflow {
  name: string;
}

const launchOf = (session: Session) => join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);

/** Calls one of Stithy's tools as the given agent (the fake Claude kept its token). */
async function call(page: Page, session: Session, name: string, args: ToolArgs) {
  const launch = JSON.parse(readFileSync(launchOf(session), "utf8"));

  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${name}`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: args,
  });

  return await toolResult(res);
}

/** The same, for a call that has to work. */
async function tool(page: Page, session: Session, name: string, args: ToolArgs) {
  const out = await call(page, session, name, args);
  expect(out.is_error, out.text).toBe(false);

  return out.text;
}

const isAssistant = (s: Session) => s.role === "assistant";

test("on the board the assistant creates tasks and proposes workflow changes", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/board`);
  // In the top bar, or over the board on a phone.
  await page.getByTitle("Ask the board assistant").filter({ visible: true }).click();
  await expect(page.getByRole("heading", { name: "Assistant" })).toBeVisible();
  await expect(page.getByText("Ask about the board")).toBeVisible();
  await shot("assistant-empty");

  // The first message starts the conversation.
  await page.getByLabel("Message to the assistant").fill("What is on the board?");
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("What is on the board?");
  // Its mode and usage show under the prompt from the start, as a session's do.
  await expect(page.getByRole("region", { name: "Assistant" }).getByRole("button", { name: /^Mode:/ })).toBeVisible();
  const view = await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`);
  expect(view.session.role).toBe("assistant");
  expect(view.session.task_id).toBeNull();

  // Its tools work on the board.
  await tool(page, view.session, "create_task", { title: "Add rate limiting", labels: ["api"] });

  const workflow = await api.call<{ name: string; states: { id: string; name: string }[] }>(
    "GET",
    `/projects/${project.id}/workflow`,
  );

  await tool(page, view.session, "propose_workflow", {
    workflow: { ...workflow, name: "Team flow", states: [...workflow.states, { id: "shipped", name: "Shipped" }] },
    summary: "Adds a **Shipped** column after Done.",
  });

  // On a wide screen it opens in the workflow editor's canvas, beside the conversation, as unsaved changes.
  if (!isPhone(page)) {
    await expect(page).toHaveURL(/\/workflow\?.*proposal=true/);
    await expect(page.getByRole("note").filter({ hasText: "The proposal is in the editor below" })).toBeVisible();
    await expect(page.locator(".react-flow__node-lane", { hasText: "Shipped" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Board assistant" })).toBeVisible();
    // A conversation beside the page, not half of it: the editor keeps the room.
    expect((await page.getByRole("region", { name: "Board assistant" }).boundingBox())!.width).toBeLessThan(page.viewportSize()!.width * 0.4);
  }

  const proposal = page.getByRole("region", { name: "Proposed workflow change" });
  // Next to the conversation the details fold away.
  const more = proposal.getByRole("button", { name: "Show the details" });

  await expect(proposal).toBeVisible();

  if (await more.isVisible()) await more.click();
  await expect(proposal).toContainText("Shipped column after Done");
  await expect(proposal).toContainText("New state Shipped");
  await expect(proposal).toContainText("Renamed to “Team flow”");
  await shot("assistant-proposal");
  await proposal.getByRole("button", { name: "Apply" }).click();
  await expect(proposal).toBeHidden();
  expect((await api.call<{ name: string }>("GET", `/projects/${project.id}/workflow`)).name).toBe("Team flow");

  // The board shows the new task; the workflow has the new column.
  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByRole("link", { name: /Add rate limiting/ }).filter({ visible: true })).toBeVisible();
  expect((await api.call<{ states: { name: string }[] }>("GET", `/projects/${project.id}/workflow`)).states.map((s) => s.name)).toContain("Shipped");

  // The assistant isn't one of the agents the top bar counts (only when it waits for you).
  await page.locator('[aria-label^="Agents:"]').filter({ visible: true }).first().click();
  const agents = page.getByRole("dialog", { name: "Agents" });
  await expect(agents).toBeVisible();
  await expect(agents.getByText(project.name)).toHaveCount(0);
});

test("the assistant proposes a new workflow, and adding it gives it a board", async ({ page, project, api }) => {
  await page.goto(`/p/${project.id}/assistant`);
  await page.getByLabel("Message to the assistant").fill("Add a workflow for refining tickets");
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("refining tickets");
  const view = await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`);

  const refine = {
    name: "Refine ticket",
    initial: "backlog",
    free_moves: true,
    states: [
      { id: "backlog", name: "Backlog" },
      { id: "research", name: "Research" },
      { id: "done", name: "Done" },
    ],
    nodes: [],
    edges: [],
  };

  // As the assistant did it: `board` names the workflow it means to add (no `new`).
  const said = await tool(page, view.session, "propose_workflow", {
    board: "Refine ticket",
    workflow: refine,
    summary: "A workflow for **refining** tickets.",
  });

  expect(said).toContain("new workflow");

  const proposal = page.getByRole("region", { name: "Proposed workflow change" });
  await expect(proposal).toContainText("Proposed new workflow: Refine ticket");
  await expect(proposal).toContainText("Backlog → Research → Done");
  await proposal.getByRole("button", { name: "Add workflow" }).click();
  await expect(proposal).toBeHidden();

  const board = await api.call<{ workflows: { id: string; is_default: boolean; workflow: { name: string } }[] }>(
    "GET",
    `/projects/${project.id}/board`,
  );

  expect(board.workflows.map((w) => w.workflow.name)).toContain("Refine ticket");
  expect(board.workflows.find((w) => w.workflow.name === "Refine ticket")!.is_default).toBe(false);

  // A second one by the same name is refused, so the assistant can rename it.
  const out = await call(page, view.session, "propose_workflow", { new: true, workflow: refine, summary: "Again" });
  expect(out.is_error).toBe(true);
  expect(out.text).toContain("already has a workflow named");
});

test("the assistant's settings are the project's", async ({ page, project, api }) => {
  await page.goto(`/p/${project.id}/assistant`);
  await page.getByRole("link", { name: "Assistant settings" }).click();
  const form = page.getByRole("form", { name: "Assistant" });
  await choose(form.getByRole("combobox", { name: "Mode" }), /^Plan/);
  await form.getByLabel("Instructions").fill("Titles in English.");
  const save = form.getByRole("button", { name: "Save", exact: true });
  await save.click();
  // Saved: nothing left to save (the button is disabled while saving too, so the server is asked until it has them).
  await expect(save).toBeDisabled();
  await expect
    .poll(async () => (await api.call<{ settings: { mode: string; instructions: string } }>("GET", `/projects/${project.id}/assistant`)).settings)
    .toMatchObject({ mode: "plan", instructions: "Titles in English." });
});

test("agents' questions come to you, and your answers are kept", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose<Workflow>("plan", "review"));
  const task = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Add login" });

  // The fake planner answers at once and the plan goes to review. Nothing
  // there needs the assistant: it hasn't started.
  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  const sessions = () => api.call<Session[]>("GET", `/tasks/${task.id}/sessions`);
  await expect
    .poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state, { timeout: 20_000 })
    .toBe("plan_review");
  expect((await sessions()).some(isAssistant)).toBe(false);
  const planner = (await sessions()).find((s) => !isAssistant(s))!;

  const ask = (session: Session, questions: object[]) =>
    api.call("POST", `/sessions/${session.id}/prompt`, { text: `question ${JSON.stringify({ questions })}` });

  // An agent's question comes straight to you: the assistant doesn't start for it.
  await ask(planner, [{ question: "Which database?", header: "Database", multiSelect: false, options: [] }]);
  await expect.poll(async () => (await api.call<{ question: unknown }>("GET", `/tasks/${task.id}`)).question, { timeout: 20_000 }).not.toBeNull();
  expect((await sessions()).some(isAssistant)).toBe(false);

  // A plain question gets a box.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const fromPlanner = page.getByRole("region", { name: `Agent #${planner.number} (builder) asks` });
  await expect(fromPlanner).toContainText("Which database?", { timeout: 20_000 });
  // Put aside for later: one line, still there after a reload, and back on Show.
  await fromPlanner.getByRole("button", { name: "Later" }).click();
  await expect(fromPlanner.getByLabel("Your answer")).toBeHidden();
  await page.reload();
  await expect(fromPlanner).toContainText("Which database?");
  await expect(fromPlanner.getByLabel("Your answer")).toBeHidden();
  await fromPlanner.getByRole("button", { name: "Show question" }).click();
  await expect(fromPlanner.getByRole("radiogroup")).toHaveCount(0);
  await fromPlanner.getByLabel("Your answer").fill("SQLite");
  await fromPlanner.getByRole("button", { name: "Answer" }).click();
  await expect(fromPlanner).toBeHidden();

  // The assistant starts when you write to it; it sees the planner, not itself.
  await api.call("POST", `/tasks/${task.id}/assistant/messages`, { text: "Where are we?", attachments: [] });
  await expect.poll(async () => (await sessions()).some(isAssistant), { timeout: 20_000 }).toBe(true);
  const assistant = (await sessions()).find(isAssistant)!;
  await expect.poll(() => existsSync(launchOf(assistant))).toBe(true);
  const agents = await tool(page, assistant, "list_agents", {});
  expect(agents).toContain(`"session": ${planner.number}`);
  expect(agents).not.toContain(`"session": ${assistant.number}`);

  // The assistant's own questions, asked with Claude Code's tool, show on the
  // card and the task until answered.
  await ask(assistant, [
    {
      question: "Which login comes first?",
      header: "Login",
      multiSelect: false,
      options: [
        { label: "Passwords (Recommended)", description: "Works offline, no provider to set up" },
        { label: "OAuth", description: "GitHub and Google" },
        { label: "Both at once", description: "One bigger review" },
      ],
    },
    {
      question: "Which providers?",
      header: "Providers",
      multiSelect: true,
      options: [
        { label: "GitHub", description: "Most users have it" },
        { label: "Google", description: "For the others" },
      ],
    },
  ]);
  await expect.poll(async () => (await api.call<{ question: unknown }>("GET", `/tasks/${task.id}`)).question).not.toBeNull();
  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByRole("list", { name: "Your turn" }).getByText("Asks you")).toBeVisible();
  await shot("assistant-card");

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const question = page.getByRole("region", { name: "The assistant asks" });
  await expect(question).toContainText("Which login comes first?");
  await expect(question).toContainText("Login");
  // Numbered, the recommended one picked, the user's own words last.
  const answers = question.getByRole("radiogroup", { name: "Answers to “Which login comes first?”" });
  await expect(answers.getByRole("listitem")).toHaveCount(4);
  await expect(answers.getByRole("listitem").first()).toContainText("1.Passwords(recommended)Works offline");
  await expect(answers.getByRole("radio", { name: "Passwords" })).toBeChecked();
  await expect(answers.getByRole("listitem").last()).toContainText("4.");

  // Among the task's sessions (on a phone, under Details).
  if (!isPhone(page)) await expect(page.getByText("assistant", { exact: true })).toBeVisible();
  await shot("assistant-question");
  // One question at a time: the user steps through them.
  const pager = question.getByRole("navigation", { name: "Questions" });
  await expect(pager).toContainText("1/2");
  await expect(question.getByText("Which providers?")).toBeHidden();
  // The recommended one let go: nothing picked skips the question.
  await answers.getByText("Passwords", { exact: true }).click();
  await expect(answers.getByRole("radio", { name: "Passwords" })).not.toBeChecked();
  // Next up to the last question; only there Answer, once anything is answered.
  await expect(question.getByRole("button", { name: "Answer" })).toHaveCount(0);
  await question.getByRole("button", { name: "Next", exact: true }).click();
  await expect(pager).toContainText("2/2");
  const providers = question.getByRole("group", { name: "Answers to “Which providers?”" });
  await expect(question.getByRole("button", { name: "Answer" })).toBeDisabled();
  await providers.getByText("GitHub").click();
  await providers.getByText("Google").click();
  await expect(providers.getByRole("checkbox", { name: "Google" })).toBeChecked();
  await expect(question.getByRole("button", { name: "Answer" })).toBeEnabled();
  await pager.getByRole("button", { name: "Previous question" }).click();
  await expect(pager).toContainText("1/2");
  await question.getByLabel("Your answer to “Which login comes first?”").fill("Passwords, but keep OAuth in mind");
  await expect(answers.getByRole("radio", { name: "Something else" })).toBeChecked();
  await question.getByRole("button", { name: "Next", exact: true }).click();
  await question.getByRole("button", { name: "Answer" }).click();
  await expect(question).toBeHidden();

  const events = await api.call<{ kind: string; message: string }[]>("GET", `/tasks/${task.id}/events`);
  const answered = events.filter((e) => e.kind === "question").map((e) => e.message);
  expect(answered).toContain(
    "Answered:\n- “Which login comes first?” → Passwords, but keep OAuth in mind\n- “Which providers?” → GitHub, Google",
  );
  expect(answered).toContain("Answered “Which database?”: SQLite");

  // Your answers are kept in the project's knowledge (its plugin hears them), as decisions for the next questions.
  await page.goto(`/p/${project.id}/views/knowledge/entries?at=${encodeURIComponent("show=all&category=Decision")}`);
  const decisions = page.frameLocator('iframe[title="Knowledge, a view of Knowledge"]').getByRole("list", { name: "Knowledge" });
  await expect(decisions.getByRole("listitem", { name: /^K\d/ })).toHaveCount(3);
  await expect(decisions.getByRole("listitem", { name: /Which database\?/ })).toContainText("SQLite");
  await shot("assistant-decisions");
  expect(await tool(page, assistant, "knowledge_search", { query: "database" })).toContain("Which database?");
});

test("every task has a chat with the assistant", async ({ page, project, api, shot }) => {
  const task = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Add login" });
  const assistants = async () => (await api.call<Session[]>("GET", `/tasks/${task.id}/sessions`)).filter(isAssistant);
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("tab", { name: "Assistant" }).click();
  const chat = page.getByRole("region", { name: "Assistant" });
  await expect(chat.getByText("Talk to the assistant about this task")).toBeVisible();
  // It doesn't run until you write to it.
  expect(await assistants()).toHaveLength(0);
  await shot("assistant-task-chat-empty");

  // A suggestion to finish goes into the box; sending starts the assistant.
  await chat.getByRole("button", { name: "Please also…" }).click();
  const box = chat.getByLabel("Message to the assistant");
  await expect(box).toBeFocused();
  await expect(box).toHaveValue("Please also ");
  await box.pressSequentially("handle empty passwords");
  await chat.getByRole("button", { name: "Send" }).click();
  await expect.poll(async () => (await assistants()).length, { timeout: 20_000 }).toBe(1);
  const assistant = (await assistants())[0]!;
  expect(assistant.task_id).toBe(task.id);
  // As a chat its instructions come with its first prompt.
  await expect.poll(() => existsSync(launchOf(assistant)) && readFileSync(launchOf(assistant), "utf8").includes("the assistant on task #1")).toBe(true);
  const launch = readFileSync(launchOf(assistant), "utf8");
  expect(launch).toContain("[Stithy] Task #1 is in Backlog");
  // Your words show without the line Stithy puts on top.
  const log = chat.getByRole("log");
  await expect(log.getByText("Please also handle empty passwords").first()).toBeVisible({ timeout: 20_000 });
  // (The fake Claude's echo repeats the whole prompt; your bubble doesn't.)
  await expect(log.getByText("[Stithy] Task #1")).toHaveCount(1);
  await expect(log.getByText("[Stithy] Task #1")).toContainText("echo:");
  // Its mode and usage show under the prompt, as a session's do.
  await expect(chat.getByRole("button", { name: /^Mode:/ })).toBeVisible();

  // The next message goes to the same conversation.
  await box.fill("Where are we?");
  await chat.getByRole("button", { name: "Send" }).click();
  await expect(log.getByText("Where are we?").first()).toBeVisible({ timeout: 20_000 });
  expect(await assistants()).toHaveLength(1);
  await shot("assistant-task-chat");

  // A new conversation is a new session.
  await chat.getByRole("button", { name: "New conversation" }).click();
  await expect.poll(async () => (await assistants()).length).toBe(2);
});

test("a task's chat stays clear of the task's buttons below it", async ({ page, project, api }) => {
  // A workflow with a button in Backlog: on a phone the buttons are a bar below the page.
  await api.call("POST", `/library?project=${project.id}`, {
    name: "code-reviewer",
    description: "Reviews changes",
    harness: "claude",
    access: "read_only",
    instructions: "Review the changes.",
    subagents: [],
  });
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("ai_review"));
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Add login" });
  // A short screen: less room than the chat once asked for (60% of the height).
  await page.setViewportSize({ width: page.viewportSize()!.width, height: 560 });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("tab", { name: "Assistant" }).click();

  const box = page.getByRole("region", { name: "Assistant" }).getByLabel("Message to the assistant");
  await expect(box).toBeInViewport({ ratio: 1 });
  // Nothing on top of it.
  expect(
    await box.evaluate((el) => {
      const r = el.getBoundingClientRect();

      return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    }),
  ).toBe(true);
});

test("the assistant proposes an automation: it opens in the editor and is saved from there", async ({ page, project, api }) => {
  await api.call("POST", `/projects/${project.id}/assistant`, { text: "Make release notes for each tag" });
  const view = await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`);

  await expect.poll(async () => (await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`)).session.state, { timeout: 15_000 }).toBe("idle");

  const said = await tool(page, view.session, "automations_propose", {
    name: "Release notes",
    summary: "A task with the release notes for **each new tag**, as K1 says.",
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "tag", pattern: "v*" },
        { id: "s", x: 300, y: 0, type: "create_task", title: "Release notes for {{input}}", description: "", labels: [] },
      ],
      edges: [{ from: "t", to: "s", on: "done" }],
    },
  });

  expect(said).toContain("above your conversation");

  // Above the assistant's conversation while it waits; "K1" in its summary leads to that entry.
  await page.goto(`/p/${project.id}/assistant`);
  const beside = page.frameLocator('iframe[title="Proposed automation, a view of Automations"]');
  const proposed = beside.getByRole("region", { name: "Proposed automation" });
  await expect(proposed).toContainText("Proposed automation: Release notes");
  await proposed.getByRole("link", { name: "K1" }).click();
  await expect(page).toHaveURL(/\/views\/knowledge\/entries\?at=K1$/);
  await page.goto(`/p/${project.id}/assistant`);
  await proposed.getByRole("button", { name: "Open in the editor" }).click();
  await expect(page).toHaveURL(/\/views\/automations\/automations\?at=new%3Fproposal$/);

  // On the Automations page, with the way to the assistant.
  await page.goto(`/p/${project.id}/views/automations/automations`);
  const ui = page.frameLocator('iframe[title="Automations, a view of Automations"]');
  await expect(ui.getByRole("button", { name: "Ask the assistant" })).toBeVisible();
  const card = ui.getByRole("region", { name: "Proposed automation" });
  await expect(card).toContainText("Proposed automation: Release notes");
  await expect(card.getByLabel("What it does")).toContainText("When a tag v* is pushed: Create a task");
  await expect(card).toContainText("each new tag");
  // Nothing is saved yet.
  await expect(ui.getByText("No automations yet")).toBeVisible();

  await card.getByRole("button", { name: "Open in the editor" }).click();
  await expect(page).toHaveURL(/at=new%3Fproposal$/);
  await expect(ui.getByRole("note", { name: "The assistant's proposal" })).toContainText("not saved yet");
  await expect(ui.locator("#automation-name")).toHaveValue("Release notes");
  await ui.getByRole("button", { name: "Create", exact: true }).click();
  // Its runs start by themselves: Stithy asks to let Automations act as the person.
  // (Once: the other device's test may have let it already.)
  await page
    .getByRole("dialog", { name: "Let Automations act as you?" })
    .getByRole("button", { name: "Let it" })
    .click({ timeout: 3000 })
    .catch(() => null);
  await expect(page).not.toHaveURL(/at=new/);
  await expect(ui.getByRole("note", { name: "The assistant's proposal" })).toHaveCount(0);

  await page.goto(`/p/${project.id}/views/automations/automations`);
  await expect(ui.getByRole("listitem", { name: "Release notes" })).toContainText("When a tag v* is pushed");
  await expect(ui.getByRole("region", { name: "Proposed automation" })).toHaveCount(0);
  // The assistant heard that it was saved, and nothing waits above its conversation.
  await page.goto(`/p/${project.id}/assistant`);
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("saved your proposed automation", { timeout: 15_000 });
  await expect(page.locator('iframe[title="Proposed automation, a view of Automations"]')).toHaveCount(0);
});

test("the assistant finds a workflow in the marketplace and proposes it; the person opens it there", async ({ page, project, api, shot }) => {
  await api.call("POST", `/projects/${project.id}/assistant`, { text: "I want to try out ideas quickly" });
  const view = await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`);

  await expect.poll(async () => (await api.call<{ session: Session }>("GET", `/projects/${project.id}/assistant`)).session.state, { timeout: 15_000 }).toBe("idle");

  const found = await tool(page, view.session, "marketplace_search", { query: "spike", kind: "workflow" });
  expect(found).toContain('"id": "spike"');
  await tool(page, view.session, "marketplace_propose", { catalog: "stithy", kind: "workflow", id: "spike", why: "Plan, read the plan, build: no review, for trying out an idea." });

  // Beside the conversation: it opens in the marketplace, which leads back.
  await page.goto(`/p/${project.id}/assistant`);
  const card = page.getByRole("region", { name: "Proposed from the marketplace" });
  await expect(card).toContainText("From the marketplace: Spike");
  await expect(card).toContainText("no review, for trying out an idea");
  await shot("assistant-marketplace-proposal");
  await card.getByRole("link", { name: "Open in the marketplace" }).click();
  await expect(page).toHaveURL(/\/marketplace\/workflows\?/);
  await expect(page.getByRole("list", { name: "Workflows" }).getByRole("listitem")).toHaveCount(1);
  await page.getByRole("link", { name: "Back to the assistant" }).click();

  // Dismissed, it goes.
  await card.getByRole("button", { name: "Dismiss" }).click();
  await expect(card).toHaveCount(0);
});
