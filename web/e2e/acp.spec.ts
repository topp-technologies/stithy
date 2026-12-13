import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { demoAcp } from "./demo-acp";
import { e2eEnv } from "./env";
import { Api, expect, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { makeRepo } from "./repos";

// Sessions without a terminal: Stithy's scripted ACP agent
// (`stithyd acp-demo-agent`, the harness `demo-acp`) runs under its holder,
// and the daemon talks to it over the Agent Client Protocol. The chat is the
// session: no terminal, permission asked with the agent's own options.

interface Session {
  id: string;
  state: string;
  activity: string | null;
  permission_mode: string | null;
  harness_session_id: string | null;
  model: string | null;
}

const start = async (api: Api, projectId: string, prompt: string, extra: Record<string, string> = {}) => {
  await demoAcp(api);
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${projectId}/worktrees`);

  return api.call<Session>("POST", `/projects/${projectId}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "demo-acp",
    prompt,
    ...extra,
  });
};

const stateOf = (api: Api, id: string) => async () => (await api.call<Session>("GET", `/sessions/${id}`)).state;

test("a session without a terminal: the chat is the session, and the agent asks with its own options", async ({ page, project, api, shot }) => {
  const started = await start(api, project.id, "Note that the README needs a section on tests");
  const notes = join(project.path, "ACP-NOTES.md");

  // It asks before it writes, as its mode says.
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).activity, { timeout: 20_000 }).toBe(
    "Permission: Write ACP-NOTES.md",
  );
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const views = page.getByRole("group", { name: "View" });
  await expect(views.getByRole("button", { name: "Chat" })).toBeVisible();
  await expect(views.getByRole("button", { name: "Terminal" })).toHaveCount(0);
  await expect(views.getByRole("button", { name: "Split" })).toHaveCount(0);

  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("Note that the README needs a section on tests");
  await expect(log.getByRole("group", { name: "Tool: Todo list" })).toContainText("1 of 2 done");
  await expect(log.getByRole("group", { name: "Tool: List files" })).toBeVisible();

  const answer = page.getByRole("group", { name: "Answer the agent" });
  await expect(page.getByText("Needs you:", { exact: true })).toBeVisible();
  await expect(answer.getByRole("button")).toHaveText(["Allow", "Always allow", "Reject"]);
  await expect(page.getByRole("button", { name: "Answer in the terminal" })).toHaveCount(0);
  await shot("acp-permission");
  await answer.getByRole("button", { name: "Allow", exact: true }).click();

  await expect(log).toContainText("I noted your request in ACP-NOTES.md.");
  await expect.poll(stateOf(api, started.id)).toBe("idle");
  expect(readFileSync(notes, "utf8")).toBe("- Note that the README needs a section on tests\n");
  await expect(log.getByRole("group", { name: "Tool: Todo list" })).toContainText("2 of 2 done");

  // A prompt from the page; rejected, the file stays as it was.
  const prompt = page.getByRole("textbox", { name: "Prompt" });
  await prompt.fill("Also note the changelog");
  await page.getByRole("button", { name: "Send prompt" }).click();
  await expect(answer.getByRole("button", { name: "Reject" })).toBeVisible({ timeout: 20_000 });
  await answer.getByRole("button", { name: "Reject" }).click();
  await expect(log).toContainText("Okay, I left ACP-NOTES.md alone.");
  await expect.poll(stateOf(api, started.id)).toBe("idle");
  expect(readFileSync(notes, "utf8")).toBe("- Note that the README needs a section on tests\n");

  // The modes are Stithy's, the same for every agent; "Always allow" an edit accepts edits from now on.
  const chip = page.getByRole("button", { name: /^Mode:/ });
  await expect(chip).toHaveText("Mode: Manual");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "And the license" });
  await answer.getByRole("button", { name: "Always allow" }).click();
  await expect(chip).toHaveText("Mode: Accept edits");
  await expect.poll(() => readFileSync(notes, "utf8"), { timeout: 20_000 }).toContain("- And the license");
  await expect.poll(stateOf(api, started.id)).toBe("idle");

  // Plan: the agent goes into its own plan mode, and nothing changes.
  const pick = async (mode: RegExp) => {
    await chip.click();
    await page.getByRole("menu", { name: "Mode" }).getByRole("menuitemradio", { name: mode }).click();
  };

  await pick(/^Plan/);
  await expect(chip).toHaveText("Mode: Plan");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "And the roadmap" });
  await expect(log).toContainText("In plan mode I'd only add your request to ACP-NOTES.md.", { timeout: 20_000 });
  await expect.poll(stateOf(api, started.id)).toBe("idle");
  expect(readFileSync(notes, "utf8")).not.toContain("roadmap");

  // Out of Plan, in Accept edits, Stithy allows its edits without asking you.
  await pick(/^Accept edits/);
  await expect(chip).toHaveText("Mode: Accept edits");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "And the docs" });
  await expect.poll(() => readFileSync(notes, "utf8"), { timeout: 20_000 }).toContain("- And the docs");
  await expect.poll(stateOf(api, started.id)).toBe("idle");
  // Each turn keeps its own tool calls, though the agent names them alike; the model is the one the agent said.
  await expect(log.getByRole("group", { name: "Tool: List files" })).toHaveCount(5);
  expect((await api.call<Session>("GET", `/sessions/${started.id}`)).model).toBe("demo");
  await shot("acp-chat");
});

test("Interrupt stops the turn and the agent stays; a stopped session resumes its conversation", async ({ page, project, api }) => {
  const started = await start(api, project.id, "Take it slow");
  await expect.poll(stateOf(api, started.id), { timeout: 20_000 }).toBe("working");

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("Step 2 of 60.", { timeout: 10_000 });
  await page.getByRole("button", { name: "Interrupt" }).click();
  await expect(log).toContainText("Stopped.");
  await expect.poll(stateOf(api, started.id)).toBe("idle");

  // The agent is still there: it takes the next prompt.
  await api.call("POST", `/sessions/${started.id}/mode`, { mode: "acceptEdits" });
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "Note the build" });
  await expect(log).toContainText("I noted your request in ACP-NOTES.md.", { timeout: 20_000 });
  await expect.poll(stateOf(api, started.id)).toBe("idle");

  // Stopped, then resumed: the agent loads its conversation, the chat keeps what was said.
  await page.getByRole("toolbar", { name: "Session actions" }).getByRole("button", { name: "Stop" }).click();
  await expect.poll(stateOf(api, started.id)).toBe("exited");
  await expect(page.getByText("This session has exited. Resume continues the conversation; Fork starts a new branch of it.")).toBeVisible();
  await page.getByRole("button", { name: "Resume" }).click();
  await expect.poll(stateOf(api, started.id), { timeout: 20_000 }).toBe("idle");
  await api.call("POST", `/sessions/${started.id}/mode`, { mode: "acceptEdits" });
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "Note the docs" });
  await expect.poll(() => readFileSync(join(project.path, "ACP-NOTES.md"), "utf8"), { timeout: 20_000 }).toContain("- Note the docs");
  await expect(log).toContainText("Note the build");
  await expect(log).not.toContainText("A new conversation");

  // Forked: the agent copies its conversation, the fork's chat starts with the parent's.
  await expect.poll(stateOf(api, started.id)).toBe("idle");
  const forked = await api.call<Session>("POST", `/sessions/${started.id}/fork`, { prompt: "Note the fork" });
  await expect.poll(() => readFileSync(join(project.path, "ACP-NOTES.md"), "utf8"), { timeout: 20_000 }).toContain("- Note the fork");
  await page.goto(`/p/${project.id}/sessions/${forked.id}`);
  const forkLog = page.getByRole("log", { name: "Conversation" });
  await expect(forkLog).toContainText("Note the build");
  await expect(forkLog).toContainText("Note the fork");
  await expect(forkLog).not.toContainText("A new conversation");
});

test("the agent keeps working while the server restarts, and the server picks the conversation up again", async ({ browser, page }) => {
  test.skip(isPhone(page), "the server's side only: once is enough");
  const own = await ownDaemon(browser, page);

  try {
    const path = makeRepo(e2eEnv("PROJECTS"), `acp-restart-${process.pid}`);
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path });
    const started = await start(own.api, project.id, "Take it slow");
    await expect.poll(stateOf(own.api, started.id), { timeout: 20_000 }).toBe("working");

    await own.restart();

    // The holder kept the agent; the daemon connects to it again and the turn goes on.
    await own.page.goto(`/p/${project.id}/sessions/${started.id}`);
    const log = own.page.getByRole("log", { name: "Conversation" });
    await expect(log).toContainText("Step 6 of 60.", { timeout: 20_000 });
    expect(await stateOf(own.api, started.id)()).toBe("working");
    await own.page.getByRole("button", { name: "Interrupt" }).click();
    await expect(log).toContainText("Stopped.");
    await expect.poll(stateOf(own.api, started.id)).toBe("idle");
    expect(existsSync(join(path, "ACP-NOTES.md"))).toBe(false);
  } finally {
    await own.close();
  }
});

test("an admin adds an ACP agent by its command; its modes and models are what it says", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;
  // SAFETY: global-setup wrote this file with these fields, for the tests' own daemons.
  const { stithyd } = JSON.parse(readFileSync(process.env.STITHY_E2E_DAEMON!, "utf8")) as { stithyd: string };

  try {
    await p.goto("/settings/agents");
    const section = p.getByRole("heading", { name: "AGENTS WITHOUT A TERMINAL" });
    await expect(section).toBeVisible();
    await p.getByRole("button", { name: "Add an agent" }).click();
    const form = p.getByRole("form", { name: "Add an agent" });
    await form.getByLabel("Name").fill("House agent");
    await form.getByLabel("Command").fill(stithyd);
    await form.getByLabel("Arguments").fill("acp-demo-agent");
    await form.getByLabel("Its files").fill("$XDG_DATA_HOME/stithy/demo/acp\n~/.local/share/stithy/demo/acp");
    // Its keys are set on each runner, not here.
    await expect(form.getByRole("note")).toContainText(`[env.${stithyd}]`);
    await shot("acp-agent-add", p);
    await form.getByRole("button", { name: "Add" }).click();
    const row = p.getByRole("list", { name: "ACP agents" }).getByRole("listitem", { name: "House agent" });
    await expect(row).toContainText("acp-demo-agent");

    // Before its first session Stithy asks the agent what it offers: its models, and how hard it can think.
    const models = await own.api.call<{ id: string }[]>("GET", "/harnesses/acp-house-agent/models");
    expect(models.map((m) => m.id)).toEqual(["demo", "demo-fast"]);

    const profile = await own.api.call<{ id: string }>("POST", "/profiles", {
      name: "Hard thinker",
      harness: "acp-house-agent",
      model: null,
      permission_mode: null,
      thinking: "high",
      settings: {},
      args: [],
    });

    // It is a harness: a session with it has no terminal, and the modes are the agent's own.
    const path = makeRepo(e2eEnv("PROJECTS"), `acp-agent-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`);
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path });
    const started = await start(own.api, project.id, "Note the house rules", { harness: "acp-house-agent", profile_id: profile.id });
    await expect.poll(async () => (await own.api.call<Session>("GET", `/sessions/${started.id}`)).activity, { timeout: 20_000 }).toBe("Permission: Write ACP-NOTES.md");
    await p.goto(`/p/${project.id}/sessions/${started.id}`);
    await expect(p.getByRole("log", { name: "Conversation" })).toContainText("Reading the request, thinking high.");
    await expect(p.getByRole("group", { name: "View" }).getByRole("button", { name: "Terminal" })).toHaveCount(0);
    await p.getByRole("group", { name: "Answer the agent" }).getByRole("button", { name: "Allow", exact: true }).click();
    await expect.poll(stateOf(own.api, started.id), { timeout: 20_000 }).toBe("idle");
    expect(readFileSync(join(path, "ACP-NOTES.md"), "utf8")).toContain("- Note the house rules");
    const chip = p.getByRole("button", { name: /^Mode:/ });
    await expect(chip).toHaveText("Mode: Manual");
    await chip.click();
    await expect(p.getByRole("menu", { name: "Mode" }).getByRole("menuitemradio")).toHaveText([/^Manual/, /^Accept edits/, /^Plan/, /^Auto/]);
    await p.keyboard.press("Escape");

    // Not removed while its session runs; it can be changed.
    await p.goto("/settings/agents");
    await row.getByRole("button", { name: "Remove House agent" }).click();
    await p.getByRole("dialog", { name: "Remove House agent?" }).getByRole("button", { name: "Remove" }).click();
    await expect(p.getByRole("alert").filter({ hasText: "House agent has sessions running" })).toBeVisible();
    await row.getByRole("button", { name: "Change House agent" }).click();
    const change = p.getByRole("form", { name: "Change House agent" });
    await change.getByLabel("Name").fill("House agent (ACP)");
    await change.getByRole("button", { name: "Save" }).click();
    await expect(p.getByRole("list", { name: "ACP agents" }).getByRole("listitem", { name: "House agent (ACP)" })).toBeVisible();
    await own.api.call("POST", `/sessions/${started.id}/stop`);
    await expect.poll(stateOf(own.api, started.id)).toBe("exited");
    await own.api.call("DELETE", "/acp-agents/house-agent");
    await p.reload();
    await expect(p.getByRole("list", { name: "ACP agents" })).toHaveCount(0);
  } finally {
    await own.close();
  }
});
