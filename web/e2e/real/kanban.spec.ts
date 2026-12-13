import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { Api, expect, test } from "../fixtures";
import { git } from "../repos";

// One small task through the whole board with a real agent: plan, approve,
// build, review, accept. Run with `pnpm e2e:real` (see playwright.real.config.ts);
// it spends tokens, so prompts ask for brevity and the models are the cheapest.

const BRIEF =
  "Keep it short to save tokens: do not think at length, use as few tool calls as possible, " +
  "and answer in two or three sentences.";

interface Agent {
  harness: "claude" | "pi" | "omp";
  /** Environment variables, any of which lets the agent log in. */
  credentials: string[];
  /** Or another way to tell it's logged in. */
  loggedIn?: () => boolean;
  model: string;
  thinking: string;
}

const agents: Agent[] = [
  { harness: "claude", credentials: ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"], model: "haiku", thinking: "low" },
  {
    harness: "pi",
    credentials: ["OPENROUTER_API_KEY"],
    // Fast, free and reliable with tools; nvidia/nemotron-3.5-lightning:free is the fallback.
    model: process.env.STITHY_E2E_PI_MODEL ?? "openrouter/cohere/north-mini-code:free",
    thinking: "off",
  },
  {
    harness: "omp",
    credentials: [],
    // Oh My Pi keeps its logins in ~/.omp/agent (`omp login`); the run uses them.
    loggedIn: () => existsSync(join(homedir(), ".omp/agent/agent.db")),
    model: process.env.STITHY_E2E_OMP_MODEL ?? "anthropic/claude-haiku-4-5",
    thinking: "low",
  },
];

interface Task {
  id: string;
  state: string;
  worktree_id: string | null;
}

interface Session {
  id: string;
  number: number;
  state: string;
  activity: string | null;
}

interface WorkflowNode {
  id: string;
  type: string;
  harness?: string;
  model?: string;
  profile?: string;
  mode?: string;
}

for (const agent of agents) {
  test.describe(agent.harness, () => {
    let profileId: string | undefined;

    test.beforeEach(() => {
      test.skip(
        !agent.credentials.some((name) => process.env[name]) && !agent.loggedIn?.(),
        agent.loggedIn ? `log ${agent.harness} in to run it` : `set ${agent.credentials.join(" or ")} to run it`,
      );
    });

    // Agents of a failed test must not keep spending tokens; the run's folder
    // (repos, worktrees, the agents' config and transcripts) goes in teardown.
    test.afterEach(async ({ api, project }) => {
      const { sessions } = await api
        .call<{ sessions: Session[] }>("GET", `/projects/${project.id}/sessions`)
        .catch(() => ({ sessions: new Array<Session>() }));

      for (const s of sessions.filter((s) => s.state !== "exited")) {
        await api.call("POST", `/sessions/${s.id}/stop`).catch(() => {});
      }

      if (profileId) await api.call("DELETE", `/profiles/${profileId}`).catch(() => {});
    });

    test(`${agent.harness}: a small task from backlog to done`, async ({ page, api, project, shot }) => {
      writeFileSync(join(project.path, "calc.py"), "def add(a, b):\n    return a + b\n");
      git(project.path, "add", "calc.py");
      git(project.path, "commit", "-q", "-m", "Add calc.py");

      if (agent.harness === "claude") trust(project.path);

      const profile = await api.call<{ id: string; name: string }>("POST", "/profiles", {
        name: `Real e2e ${agent.harness}`,
        harness: agent.harness,
        model: agent.model,
        permission_mode: null,
        thinking: agent.thinking,
        settings: {},
        args: [],
      });

      profileId = profile.id;
      const workflow = await api.compose<{ name: string; nodes: WorkflowNode[] }>("plan", "review");

      for (const node of workflow.nodes.filter((n) => n.type === "start_session")) {
        // pi and omp plan read-only; approving switches them to a working mode.
        Object.assign(node, {
          harness: agent.harness,
          profile: profile.name,
          model: undefined,
          mode: agent.harness === "pi" || agent.harness === "omp" ? "plan" : undefined,
        });
      }

      await api.call("PUT", `/projects/${project.id}/workflow`, workflow);

      const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, {
        title: "Add a sub function",
        description: `In calc.py, add a function sub(a, b) that returns a - b, next to add. ${BRIEF}`,
      });

      await page.goto(`/p/${project.id}/tasks/${task.id}`);

      await press(page, "Start planning");
      await reach(api, task.id, "plan_review");
      const plan = await api.call<{ content: string }>("GET", `/tasks/${task.id}/documents/plan`);
      expect(plan.content).toMatch(/sub/);
      await shot(`real-${agent.harness}-plan-review`);

      await press(page, "Approve plan");
      const built = await reach(api, task.id, "code_review");
      const worktrees = await api.call<{ id: string; path: string }[]>("GET", `/projects/${project.id}/worktrees`);
      const worktree = worktrees.find((w) => w.id === built.worktree_id)!.path;
      const check = "import calc; assert calc.add(2, 3) == 5 and calc.sub(5, 3) == 2; print('ok')";
      expect(execFileSync("python3", ["-I", "-c", `import sys; sys.path.insert(0, '.'); ${check}`], { cwd: worktree, encoding: "utf8" })).toBe("ok\n");
      await api.call("GET", `/tasks/${task.id}/documents/summary`);
      await shot(`real-${agent.harness}-code-review`);

      await press(page, "Accept");
      await reach(api, task.id, "done");
      // Accepting stops the task's agents.
      await expect
        .poll(async () => (await api.call<Session[]>("GET", `/tasks/${task.id}/sessions`)).filter((s) => s.state !== "exited"))
        .toEqual([]);
    });
  });
}

/**
 * Marks a repository as trusted in the run's Claude Code config, as answering
 * its folder trust question would. It covers the repository's worktrees too.
 */
function trust(path: string) {
  const file = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, ".claude.json");
  const config = JSON.parse(readFileSync(file, "utf8"));
  config.projects = { ...config.projects, [path]: { hasTrustDialogAccepted: true } };
  writeFileSync(file, JSON.stringify(config));
}

interface Round {
  number: number;
  verdict: "changes" | "approved";
  handed_over: boolean;
  reviewer_session_id: string | null;
  comments: { path: string }[];
}

// A builder and a fresh read-only reviewer (a library agent) go back and forth,
// then a person accepts. Claude Code only: one harness is enough to see the loop.
test.describe("claude: build ⇄ review", () => {
  let profileId: string | undefined;

  test.beforeEach(() => {
    test.skip(
      !["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"].some((name) => process.env[name]),
      "set CLAUDE_CODE_OAUTH_TOKEN or ANTHROPIC_API_KEY to run it",
    );
  });

  test.afterEach(async ({ api, project }) => {
    const { sessions } = await api
      .call<{ sessions: Session[] }>("GET", `/projects/${project.id}/sessions`)
      .catch(() => ({ sessions: new Array<Session>() }));

    for (const s of sessions.filter((s) => s.state !== "exited")) {
      await api.call("POST", `/sessions/${s.id}/stop`).catch(() => {});
    }

    if (profileId) await api.call("DELETE", `/profiles/${profileId}`).catch(() => {});
  });

  test("claude: a builder and a reviewer agent take turns, then a person accepts", async ({ page, api, project, shot }) => {
    writeFileSync(join(project.path, "calc.py"), "def add(a, b):\n    return a + b\n");
    git(project.path, "add", "calc.py");
    git(project.path, "commit", "-q", "-m", "Add calc.py");
    trust(project.path);

    const profile = await api.call<{ id: string; name: string }>("POST", "/profiles", {
      name: "Real e2e review",
      harness: "claude",
      model: "haiku",
      permission_mode: null,
      thinking: "low",
      settings: {},
      args: [],
    });

    profileId = profile.id;
    await api.call("POST", `/library?project=${project.id}`, {
      kind: "agent",
      name: "code-reviewer",
      description: "Reviews the task's changes",
      harness: "claude",
      profile: profile.name,
      access: "read_only",
      instructions:
        `You review code; you don't change it. ${BRIEF} Look at the task's changes with git diff against main. ` +
        // A house rule the builder doesn't know, so the first round asks for changes.
        "House rule: every function needs a comment line `# reviewed` directly above it. " +
        "If something must change, comment on that line with the add_review_comment tool (at most one comment), " +
        'then call press_task_button with button "request_changes" and a one-sentence review as input. ' +
        'If the change does what the task asks, call press_task_button with button "approve".',
      uses_instructions: [],
      skills: [],
      mcp_servers: [],
      subagents: [],
    });
    const workflow = await api.compose<{ name: string; nodes: WorkflowNode[] }>("ai_review");

    // SAFETY: the workflow's agent steps have a role, its round step a limit.
    for (const node of workflow.nodes as (WorkflowNode & { role?: string; limit?: number })[]) {
      if (node.type === "start_session" && node.role === "builder") node.profile = profile.name;

      if (node.type === "record_round" && node.limit) node.limit = 2;
    }

    await api.call("PUT", `/projects/${project.id}/workflow`, workflow);

    const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, {
      title: "Add a sub function",
      description: `In calc.py, add a function sub(a, b) that returns a - b, next to add. ${BRIEF}`,
    });

    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    await press(page, "Start");

    // Approved, or handed over at the limit: either way a person reviews now.
    const reviewed = await reach(api, task.id, "code_review");
    const rounds = await api.call<Round[]>("GET", `/tasks/${task.id}/rounds`);
    expect(rounds.length).toBeGreaterThanOrEqual(1);
    expect(rounds.every((r) => r.reviewer_session_id)).toBe(true);
    const last = rounds[rounds.length - 1]!;
    expect(last.verdict === "approved" || last.handed_over).toBe(true);
    // The first reviewer found the house rule broken; the builder heard about it.
    expect(rounds[0]!.verdict).toBe("changes");
    expect(rounds.length).toBeGreaterThanOrEqual(2);

    const sessions = await api.call<(Session & { role: string | null; agent: string | null })[]>(
      "GET",
      `/tasks/${task.id}/sessions`,
    );

    const reviewers = sessions.filter((s) => s.role === "reviewer");
    // One fresh reviewer per round, each stopped when it decided.
    expect(reviewers.length).toBe(rounds.length);
    expect(reviewers.every((s) => s.agent === "code-reviewer" && s.state === "exited")).toBe(true);

    const worktrees = await api.call<{ id: string; path: string }[]>("GET", `/projects/${project.id}/worktrees`);
    const worktree = worktrees.find((w) => w.id === reviewed.worktree_id)!.path;
    const check = "import calc; assert calc.add(2, 3) == 5 and calc.sub(5, 3) == 2; print('ok')";
    expect(execFileSync("python3", ["-I", "-c", `import sys; sys.path.insert(0, '.'); ${check}`], { cwd: worktree, encoding: "utf8" })).toBe("ok\n");
    expect(readFileSync(join(worktree, "calc.py"), "utf8")).toContain("# reviewed");
    await page.reload();
    // The rounds are steps in the task's story.
    await page.getByRole("navigation", { name: "Timeline" }).getByRole("button", { name: /AI review round 1/ }).click();
    await expect(page.getByRole("region", { name: "Review rounds" })).toBeVisible();
    await shot("real-claude-review-rounds");

    await press(page, "Accept");
    await reach(api, task.id, "done");
  });
});

/** Presses a workflow button on the task page and confirms its dialog. */
async function press(page: Page, label: string) {
  await page.getByRole("button", { name: label, exact: true }).first().click();
  const dialog = page.getByRole("dialog", { name: label });
  await dialog.getByRole("button", { name: label, exact: true }).click();
  await expect(dialog).toBeHidden();
}

/**
 * Waits for the task to reach `state`. Fails early, with the reason, when an
 * action fails or an agent stops to ask something.
 */
async function reach(api: Api, taskId: string, state: string): Promise<Task> {
  const deadline = Date.now() + 8 * 60_000;

  for (;;) {
    const task = await api.call<Task>("GET", `/tasks/${taskId}`);

    if (task.state === state) return task;
    const events = await api.call<{ kind: string; message: string }[]>("GET", `/tasks/${taskId}/events`);
    const failed = events.find((e) => e.kind === "action_failed");

    if (failed) throw new Error(`workflow action failed: ${failed.message}`);
    const sessions = await api.call<Session[]>("GET", `/tasks/${taskId}/sessions`);
    const asking = sessions.find((s) => s.state === "waiting");

    if (asking) throw new Error(`agent #${asking.number} needs the user: ${asking.activity}`);

    if (Date.now() > deadline) throw new Error(`task stayed in ${task.state}, not ${state}`);
    await new Promise((resolve) => setTimeout(resolve, 2000));
  }
}
