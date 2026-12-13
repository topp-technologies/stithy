import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { expect, isPhone, serverPort, test, toolResult, turnView, type ToolArgs } from "./fixtures";
import type { JsonValue } from "../src/parse";

type Session = { id: string; number: number; state: string; role: string | null };

type Node = { id: string; type: string; prompt?: string; role?: string | null };

type Comment = { id: string; author: string; body: string; sent_at: number | null; done_at: number | null };

/** A GitHub that keeps what Stithy sends it; the pull request's head is the bare remote's. */
async function fakeGitHub(remote: string) {
  const forge = {
    opened: new Array<{ head: string; title: string; body: string }>(),
    merged: false,
    lineComments: new Array<JsonValue>(),
    talk: new Array<JsonValue>(),
    replies: new Array<{ to: string; body: string }>(),
    /** Line threads resolved, by their first comment's id. */
    resolved: new Array<number>(),
  };

  const pull = () => {
    const branch = forge.opened[0]?.head ?? "main";
    const sha = execFileSync("git", ["-C", remote, "rev-parse", `refs/heads/${branch}`], { encoding: "utf8" }).trim();

    return {
      number: 5,
      title: forge.opened[0]?.title ?? "",
      state: forge.merged ? "closed" : "open",
      draft: false,
      merged_at: forge.merged ? "2026-11-05T12:00:00Z" : null,
      html_url: "https://github.com/acme/app/pull/5",
      head: { sha },
    };
  };

  const body = async (req: IncomingMessage) => {
    let text = "";

    for await (const chunk of req) text += chunk;

    return JSON.parse(text || "{}");
  };

  const server = createServer(async (req, res) => {
    const json = (value: JsonValue) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    const path = (req.url ?? "").split("?")[0]!;

    if (req.method === "POST" && path === "/repos/acme/app/pulls") {
      forge.opened.push(await body(req));

      return json(pull());
    }

    if (path === "/repos/acme/app/pulls/5") return json(pull());

    if (path === "/repos/acme/app/pulls/5/comments") return json(forge.lineComments);

    if (path === "/repos/acme/app/pulls/5/reviews") return json([]);

    if (path === "/repos/acme/app/issues/5/comments") {
      if (req.method === "GET") return json(forge.talk);
      forge.replies.push({ to: "conversation", body: (await body(req)).body });

      return json({ id: 900 + forge.replies.length });
    }

    const thread = /^\/repos\/acme\/app\/pulls\/5\/comments\/(\d+)\/replies$/.exec(path);

    if (thread) {
      forge.replies.push({ to: `thread ${thread[1]}`, body: (await body(req)).body });

      return json({ id: 800 + forge.replies.length });
    }

    if (req.method === "POST" && path === "/graphql") {
      await body(req);
      // SAFETY: the fake's own line comments, as pushed by the test.
      const roots = (forge.lineComments as { id: number; in_reply_to_id: number | null }[]).filter((c) => c.in_reply_to_id === null);

      const nodes = roots.map((c) => ({ isResolved: forge.resolved.includes(c.id), comments: { nodes: [{ databaseId: c.id }] } }));

      return json({ data: { repository: { pullRequest: { reviewThreads: { nodes, pageInfo: { hasNextPage: false, endCursor: null } } } } } });
    }

    if (path.endsWith("/check-runs")) return json({ check_runs: [] });

    if (path.endsWith("/status")) return json({ state: "pending", total_count: 0 });
    res.writeHead(404).end("{}");
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { forge, url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

/** Calls one of Stithy's tools as the given agent (the fake Claude kept its token). */
/** Ends the fake Claude's "work …" turn in a chat. */
function finish(session: Session) {
  const dir = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "finish");
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, session.id), "");
}

async function asAgent(page: Page, session: Session, tool: string, args: ToolArgs) {
  const file = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);
  await expect.poll(() => existsSync(file)).toBe(true);
  const launch = JSON.parse(readFileSync(file, "utf8"));

  const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${tool}`, {
    headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
    data: args,
  });

  const out = await toolResult(res);
  expect(out.is_error, out.text).toBe(false);

  return out.text;
}

test("a pull request: opened on accept, comments assessed and decided, fixed, answered, merged", async ({ page, project, api, shot }) => {
  test.setTimeout(120_000);
  // The project's remote: a bare repository; the pull request lives on a fake GitHub.
  const remote = mkdtempSync(join(tmpdir(), "stithy-remote-"));
  execFileSync("git", ["init", "--bare", "-q", remote]);
  execFileSync("git", ["-C", project.path, "remote", "add", "origin", remote]);
  const github = await fakeGitHub(remote);

  try {
    await api.call("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "GitHub",
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: false, pull_requests: true },
      target_state: null,
      import_labels: false,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });
    await api.call("POST", `/library?project=${project.id}`, {
      name: "code-reviewer",
      description: "Reviews changes",
      harness: "claude",
      access: "read_only",
      instructions: "Review the changes.",
      subagents: [],
    });
    const workflow = await api.compose<{ name: string; nodes: Node[] }>("ai_review", "pull_request");

    // The fake triage agent keeps working until the test, standing in for it, is done.
    for (const n of workflow.nodes.filter((n) => n.type === "start_session" && n.role === "triager")) n.prompt = "work Read calc.py";

    // The fake committer commits what is there, on the runner, with the message the test leaves it.
    for (const n of workflow.nodes.filter((n) => n.type === "start_session" && n.role === "committer")) {
      n.prompt = "run commit: git add -A -- . ':!.message' && git -c user.name=Committer -c user.email=c@example.com commit -q -F .message && rm .message";
    }

    await api.call("PUT", `/projects/${project.id}/workflow`, workflow);

    const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Add div" });

    // Where the task is: its column, and its stage there.
    const state = async () => {
      const t = await api.call<{ state: string; stage: string | null }>("GET", `/tasks/${task.id}`);

      return t.stage ? `${t.state}:${t.stage}` : t.state;
    };

    const sessions = () => api.call<Session[]>("GET", `/tasks/${task.id}/sessions`);
    const newest = async (role: string) => (await sessions()).filter((s) => s.role === role).sort((a, b) => b.number - a.number)[0]!;
    const comments = () => api.call<Comment[]>("GET", `/tasks/${task.id}/pr-comments`);
    let path = "";

    /** The committer's commit: made on the runner, it comes back into the task's worktree. */
    const committed = (message: string) => expect.poll(() => execFileSync("git", ["-C", path, "log", "-1", "--format=%s"], { encoding: "utf8" }).trim(), { timeout: 20_000 }).toBe(message);

    const reviewAndAccept = async <R,>(message: string, push: () => Promise<R>) => {
      await expect.poll(state, { timeout: 20_000 }).toBe("review:ai");
      await expect.poll(async () => (await sessions()).some((s) => s.role === "reviewer" && s.state !== "exited")).toBe(true);

      if (message === "Raise on zero") {
        // The reviewer is told the change was asked for on the pull request, so it doesn't take it for one nobody asked for.
        const reviewerSaid = async () => JSON.stringify(await api.call<unknown>("GET", `/sessions/${(await newest("reviewer")).id}/chat`));
        await expect.poll(reviewerSaid).toContain("Reviewers of the pull request asked for these changes");
        expect(await reviewerSaid()).toContain("Handle b == 0");
      }

      await asAgent(page, await newest("reviewer"), "press_task_button", { button: "approve" });
      await expect.poll(state).toBe("review:yours");

      if (message === "Add div") {
        // The dialog says who starts; stopping sessions that don't run isn't mentioned.
        // The reviewer stopped when it approved (on the runner: its exit comes a moment later).
        await expect.poll(async () => (await sessions()).filter((s) => (s.role === "reviewer" || s.role === "committer") && s.state !== "exited")).toEqual([]);
        await page.goto(`/p/${project.id}/tasks/${task.id}`);
        await page.getByRole("button", { name: "Accept", exact: true }).first().click();
        await expect(page.getByRole("dialog", { name: "Accept" })).toContainText("This will start the committer in Pull request.");
        await expect(page.getByRole("dialog", { name: "Accept" })).not.toContainText("stop the");
        await page.getByRole("dialog", { name: "Accept" }).getByRole("button", { name: "Cancel" }).click();
      }

      // The message for the fake committer, which takes it with the work to the runner.
      writeFileSync(join(path, ".message"), message);
      await api.call("POST", `/tasks/${task.id}/buttons/accept`, {});
      // A committer commits the work; the user checks the commits and pushes.
      await expect.poll(async () => (await sessions()).some((s) => s.role === "committer")).toBe(true);
      await expect.poll(state, { timeout: 20_000 }).toBe("pull_request:commits");
      await committed(message);
      await push();
      await expect.poll(state, { timeout: 20_000 }).toBe("pull_request:open");
    };

    const pushByApi = () => api.call("POST", `/tasks/${task.id}/buttons/push`, {});

    // Built, reviewed and accepted: committed, pushed and opened.
    await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
    await expect.poll(async () => (await api.call<{ worktree_id: string | null }>("GET", `/tasks/${task.id}`)).worktree_id).not.toBeNull();
    const worktree = (await api.call<{ worktree_id: string }>("GET", `/tasks/${task.id}`)).worktree_id;
    path = (await api.call<{ id: string; path: string }[]>("GET", `/projects/${project.id}/worktrees`)).find((w) => w.id === worktree)!.path;
    writeFileSync(join(path, "calc.py"), "def div(a, b):\n    return a / b\n");
    await reviewAndAccept("Add div", async () => {
      // On the board: your turn, in the Pull request column's stage, with its buttons.
      await page.goto(`/p/${project.id}/board`);
      const card = turnView(page).getByRole("list", { name: "Your turn" }).getByRole("listitem").filter({ hasText: "Add div" });
      await expect(card).toContainText("Pull request · Check commits");
      await expect(card.getByRole("button")).toHaveText(["Push", "Request changes"]);
      await expect(card).not.toContainText("Your turn:");

      await shot("board-stages");

      // The commits on the task page: not pushed yet, each with its diff; the step in the column's pill.
      await page.goto(`/p/${project.id}/tasks/${task.id}`);
      const pill = page.getByRole("combobox", { name: "State" });
      await expect(pill).toContainText("Check commits");
      // It opens the column's steps, in order, this one marked.
      await pill.click();
      const stages = page.getByRole("list", { name: "Stages of Pull request" });
      await expect(stages.getByRole("listitem")).toHaveText(["Committing", "Check commits", "Open", "Comments"]);
      await expect(stages.locator('[aria-current="step"]')).toHaveText("Check commits");
      await expect(stages.getByRole("listitem").first().locator("svg")).toBeVisible();
      await shot("task-state-steps");
      await page.keyboard.press("Escape");
      await expect(stages).toBeHidden();
      const commits = page.getByRole("region", { name: "COMMITS", exact: true });
      const added = commits.getByRole("button", { name: /Add div/ });
      await expect(added).toContainText("not pushed");
      await added.click();
      const shown = page.getByRole("dialog", { name: /^Commit / });
      await expect(shown.getByRole("list", { name: "Files in the commit" })).toContainText("calc.py");
      await expect(shown).toContainText("return a / b");
      await shot("commit-dialog");
      await shown.getByRole("button", { name: "Close" }).click();
      const toolbar = page.getByRole("toolbar", { name: "Task actions" });
      await (isPhone(page) ? toolbar.last() : toolbar.first()).getByRole("button", { name: "Push", exact: true }).click();
      const confirm = page.getByRole("dialog", { name: "Push" });
      // No comments yet: nothing said of replies.
      await expect(confirm).toContainText("push the branch, then open the pull request");
      await expect(confirm).not.toContainText("replies");
      await confirm.getByRole("button", { name: "Push" }).click();
    });
    await expect.poll(() => github.forge.opened.length).toBe(1);
    expect(github.forge.opened[0]!.title).toBe("Add div");
    const branch = github.forge.opened[0]!.head;
    expect(execFileSync("git", ["-C", remote, "show", `${branch}:calc.py`], { encoding: "utf8" })).toContain("return a / b");

    const panel = page.getByRole("region", { name: "PULL REQUEST", exact: true });
    await page.reload();
    await expect(panel).toContainText("acme/app#5 · open");
    await expect(page.getByRole("region", { name: "COMMITS", exact: true }).getByRole("button", { name: /Add div/ })).not.toContainText("not pushed");
    await expect(panel).toContainText("No comments yet");

    // Open, with nothing to press: the reviewers' turn, not yours (and never stuck for it).
    const taskUrl = page.url();
    await page.goto(`/p/${project.id}/board`);
    await expect(turnView(page).getByRole("list", { name: "Someone else's turn" }).getByRole("listitem").filter({ hasText: "Add div" })).toContainText("Waits for the pull request's reviewers");
    await expect(turnView(page).getByRole("list", { name: "Your turn" }).getByRole("listitem").filter({ hasText: "Add div" })).toHaveCount(0);

    // Pointing at the pull request's badge shows a card: where it is, its state, and that it opens there.
    if (!isPhone(page)) {
      await turnView(page).getByRole("list", { name: "Someone else's turn" }).getByRole("listitem").filter({ hasText: "Add div" }).getByRole("list", { name: "Links" }).getByRole("link").first().hover();
      const card = turnView(page).getByRole("tooltip");
      await expect(card).toContainText("GitHub pull request");
      await expect(card).toContainText("Open");
      await expect(card).toContainText("Opens in GitHub");
    }

    await page.goto(taskUrl);
    // The task page says it too.
    await expect(page.getByRole("status").filter({ hasText: "Waits for the pull request's reviewers" })).toBeVisible();

    // Reviewers comment; a look now hands them to the triage agent.
    github.forge.lineComments.push({
      id: 1,
      in_reply_to_id: null,
      user: { login: "ann" },
      body: "Handle b == 0",
      path: "calc.py",
      line: 2,
      original_line: 2,
      html_url: "https://github.com/acme/app/pull/5#discussion_r1",
      created_at: "2026-11-05T10:00:00Z",
    });
    // A second reviewer joins the thread: it's decided once, at its newest comment.
    github.forge.lineComments.push({
      id: 2,
      in_reply_to_id: 1,
      user: { login: "cy" },
      body: "Agreed, raise instead",
      path: "calc.py",
      line: 2,
      original_line: 2,
      html_url: "https://github.com/acme/app/pull/5#discussion_r2",
      created_at: "2026-11-05T10:01:00Z",
    });
    github.forge.talk.push({
      id: 7,
      user: { login: "bob" },
      body: "Why not use a library?",
      html_url: "https://github.com/acme/app/pull/5#issuecomment-7",
      created_at: "2026-11-05T10:05:00Z",
    });
    await panel.getByRole("button", { name: "Check now" }).click();
    await expect(panel.getByRole("listitem", { name: "Comment by cy" })).toContainText("Agreed, raise instead");
    await expect(panel.getByRole("list", { name: "Open threads" }).getByRole("listitem").first()).toContainText("calc.py:2");
    await expect.poll(async () => (await sessions()).some((s) => s.role === "triager")).toBe(true);
    const triager = await newest("triager");
    const [zero, agreed, library] = await comments();
    await asAgent(page, triager, "assess_pr_comments", {
      assessments: [
        { id: zero!.id, assessment: "Dividing by zero crashes.", recommendation: "change" },
        { id: agreed!.id, assessment: "Same point: raise.", recommendation: "change", reply: "Handled in {{commit}}." },
        { id: library!.id, assessment: "A library would be overkill.", recommendation: "reply", reply: "It's one line." },
      ],
    });
    // Its turn ends (the fake chat's "work" goes on until told), then it says so.
    finish(triager);
    await api.call("POST", `/sessions/${triager.id}/prompt`, { text: "1 comment needs a code change." });
    await expect.poll(state, { timeout: 20_000 }).toBe("pull_request:comments");

    // The agent's reading and picks show; the user keeps one and rewords the other's reply.
    const annThread = panel.getByRole("list", { name: "Open threads" }).getByRole("listitem").first();
    const cy = panel.getByRole("listitem", { name: "Comment by cy" });
    const bob = panel.getByRole("listitem", { name: "Comment by bob" });
    await expect(annThread).toContainText("Handle b == 0");
    await expect(annThread).toContainText("Dividing by zero crashes.");
    await expect(annThread.getByRole("radiogroup")).toHaveCount(1);
    await expect(cy.getByRole("radio", { name: /Change code/ })).toHaveAttribute("aria-checked", "true");
    await expect(cy.getByRole("radio", { name: /Change code/ })).toContainText("suggested");
    await expect(bob.getByRole("radio", { name: /Only reply/ })).toHaveAttribute("aria-checked", "true");
    await bob.getByLabel("Reply to bob").fill("It's one line; a library is too much.");
    await bob.getByLabel("Reply to bob").blur();
    const replies = () => api.call<{ reply: string | null }[]>("GET", `/tasks/${task.id}/pr-comments`);
    await expect.poll(async () => (await replies())[2]!.reply).toBe("It's one line; a library is too much.");
    await expect(panel.getByLabel("Decisions so far")).toHaveText("1 × change code · 1 × only reply");
    await shot("pull-request-comments");

    // Change the code: the builder that did the work gets the comment, then both reviews again.
    const first = await newest("builder");
    expect(first.state).not.toBe("exited");

    if (isPhone(page)) await page.getByRole("toolbar", { name: "Task actions" }).last().getByRole("button", { name: "Change the code" }).click();
    else await page.getByRole("toolbar", { name: "Task actions" }).first().getByRole("button", { name: "Change the code" }).click();
    const dialog = page.getByRole("dialog", { name: "Change the code" });
    await dialog.getByLabel("Notes for the builder (optional)").fill("Raise ValueError.");
    await dialog.getByRole("button", { name: "Change the code" }).click();
    await expect.poll(async () => (await comments())[0]!.sent_at).not.toBeNull();
    expect((await newest("builder")).id).toBe(first.id);
    // What it was sent, from its conversation.
    const said = async () => JSON.stringify(await api.call<unknown>("GET", `/sessions/${first.id}/chat`));
    await expect.poll(said).toContain("Handle b == 0");
    expect(await said()).toContain("Raise ValueError.");
    expect(await said()).not.toContain("Why not use a library?");
    writeFileSync(join(path, "calc.py"), "def div(a, b):\n    if b == 0:\n        raise ValueError\n    return a / b\n");
    await reviewAndAccept("Raise on zero", pushByApi);

    // Pushed again and answered: the fix's reply names the commit.
    await expect.poll(() => github.forge.replies.length).toBe(2);
    const head = execFileSync("git", ["-C", remote, "rev-parse", `refs/heads/${branch}`], { encoding: "utf8" }).trim();
    expect(github.forge.replies).toEqual([
      { to: "thread 1", body: `Handled in ${head.slice(0, 8)}.` },
      { to: "conversation", body: "> Why not use a library?\n\n@bob It's one line; a library is too much." },
    ]);
    expect(github.forge.opened).toHaveLength(1);
    await page.reload();
    await expect(panel).toContainText("Nothing open: every thread was dealt with.");
    await panel.getByText("2 threads dealt with").click();
    const dealt = panel.getByRole("list", { name: "Threads dealt with" });
    await expect(dealt).toContainText("Replied: Handled in");
    await expect(dealt).toContainText("· Answered");

    // Ann answers in her thread: it is open again, with what was said so far.
    github.forge.lineComments.push({
      id: 3,
      in_reply_to_id: 1,
      user: { login: "ann" },
      body: "Thanks, and a test?",
      path: "calc.py",
      line: 2,
      original_line: 2,
      html_url: "https://github.com/acme/app/pull/5#discussion_r3",
      // After Stithy's reply, which it dated when it posted it.
      created_at: new Date(Date.now() + 60_000).toISOString(),
    });
    await panel.getByRole("button", { name: "Check now" }).click();
    const thread = panel.getByRole("list", { name: "Open threads" }).getByRole("list", { name: "Thread" });
    await expect(thread.getByRole("listitem")).toHaveCount(4);
    await expect(thread.getByRole("listitem").nth(0)).toContainText("Handle b == 0");
    await expect(thread.getByRole("listitem").nth(2)).toContainText(`Handled in ${head.slice(0, 8)}.`);
    await expect(thread.getByRole("listitem").nth(2)).toContainText("Stithy");
    await expect(thread.getByRole("listitem", { name: "Comment by ann" })).toContainText("Thanks, and a test?");
    await expect(panel.getByRole("list", { name: "Open threads" })).toContainText("calc.py:2");
    await shot("pull-request-thread");

    // Ann resolves her thread on GitHub: nothing open any more.
    github.forge.resolved.push(1);
    await panel.getByRole("button", { name: "Check now" }).click();
    await expect(panel).toContainText("Nothing open: every thread was dealt with.");
    await expect(panel.getByText("2 threads dealt with")).toBeVisible();

    // Still unfolded from before.
    if (!(await dealt.isVisible())) await panel.getByText("2 threads dealt with").click();
    await expect(dealt).toContainText("· Resolved on the forge");

    // Merged: done.
    github.forge.merged = true;
    await panel.getByRole("button", { name: "Check now" }).click();
    await expect.poll(state, { timeout: 20_000 }).toBe("done");
    const events = await api.call<{ message: string }[]>("GET", `/tasks/${task.id}/events`);
    const log = events.map((e) => e.message).join("\n");
    expect(log).toContain("Opened pull request acme/app#5");
    expect(log).toContain("3 new comments on the pull request from ann, cy, bob");
    expect(log).toContain("Posted 2 replies on acme/app#5");
    expect(log).toContain("Pull request acme/app#5 was merged");
  } finally {
    github.close();
  }
});
