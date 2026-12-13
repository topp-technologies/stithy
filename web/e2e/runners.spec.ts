import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { appendFileSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { demoAcp } from "./demo-acp";
import { e2eEnv } from "./env";
import { expect, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { makeRepo } from "./repos";

// A runner: a machine of one's own, paired with a one-time code
// under Settings → Account → Runners; agents run only there. A daemon of
// the test's own, with no runner to begin with.

/** The runner's own tmux server, stopped after the test (its agents keep running there while it is offline). */
const SOCKET = `stithy-runner-e2e-${process.pid}`;

/** `stithyd runner connect …` as a machine of its own: its home, data and tmux apart. */
function runner(args: string[], home: string): ChildProcess {
  // SAFETY: global-setup wrote this file with these fields, for the tests' own daemons.
  const { stithyd, env } = JSON.parse(readFileSync(process.env.STITHY_E2E_DAEMON!, "utf8")) as { stithyd: string; env: NodeJS.ProcessEnv };

  const logs = process.env.STITHY_E2E_LOGS ? openSync(join(process.env.STITHY_E2E_LOGS, `runner-${process.pid}.log`), "a") : null;

  return spawn(stithyd, ["runner", "connect", ...args], {
    env: {
      ...env,
      HOME: home,
      XDG_DATA_HOME: join(home, "data"),
      XDG_CONFIG_HOME: join(home, "config"),
      STITHY_RUNNER_TMUX_SOCKET: SOCKET,
      TMUX_TMPDIR: home,
      TMUX: undefined,
    },
    // STITHY_E2E_LOGS=<folder> keeps its log too, beside the daemons'.
    stdio: logs ? ["ignore", logs, logs] : "ignore",
  });
}

test("a machine is paired with a code, runs one's agents, and is said to be offline when it goes", async ({ browser, page, shot }) => {
  test.slow();
  const own = await ownDaemon(browser, page, () => ({}), false);
  const p = own.page;
  const home = mkdtempSync(join(tmpdir(), "stithy-runner-"));
  let machine: ChildProcess | null = null;

  try {
    // Without a runner, no agent starts: Stithy says to connect one.
    const path = makeRepo(e2eEnv("PROJECTS"), `runner-${process.pid}-${Date.now()}`);
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path });
    const worktrees = await own.api.call<{ id: string }[]>("GET", `/projects/${project.id}/worktrees`);
    const refused = own.api.call("POST", `/projects/${project.id}/sessions`, { worktree_id: worktrees[0]!.id, harness: "claude", prompt: "hello" });
    await expect(refused).rejects.toThrow(/400 .*Settings → Account → Runners/);
    await p.goto(`/p/${project.id}/sessions`);
    await p.getByRole("button", { name: "New session" }).first().click();
    await expect(p.getByRole("dialog").getByRole("note")).toContainText("You have no runner yet");
    await shot("no-runner", p);
    await p.keyboard.press("Escape");

    await p.goto("/account");
    const runners = p.getByTestId("runners");
    await expect(runners).toContainText("Agents run only on runners: connect one, and yours can start.");
    await runners.getByRole("button", { name: "Connect a machine" }).click();
    const command = (await runners.getByTestId("pairing-code").locator("code").textContent()) ?? "";
    const [, url, code] = /^stithyd runner connect (\S+) --code (\S+)$/.exec(command) ?? [];
    expect(url).toBe(new URL(p.url()).origin);
    expect(code).toMatch(/^[A-Z2-9]{5}-[A-Z2-9]{5}$/);
    await shot("runner-code", p);

    machine = runner([url!, "--code", code!, "--name", "Test machine"], home);
    const row = runners.getByRole("group", { name: "Test machine" });
    await expect(row).toContainText("Online", { timeout: 20_000 });
    await row.getByRole("button", { name: "Rename" }).click();
    await row.getByLabel("Name").fill("Laptop");
    await row.getByRole("button", { name: "Save" }).click();
    const laptop = runners.getByRole("group", { name: "Laptop" });
    await expect(laptop).toBeVisible();
    await shot("runners", p);

    // Its agent runs there: the session page says where.
    const session = await own.api.call<{ id: string }>("POST", `/projects/${project.id}/sessions`, { worktree_id: worktrees[0]!.id, harness: "claude", prompt: "hello" });
    await p.goto(`/p/${project.id}/sessions/${session.id}`);
    await expect.poll(async () => (await own.api.call<{ machine: { name: string; online: boolean } | null }>("GET", `/sessions/${session.id}`)).machine).toEqual({ name: "Laptop", online: true });
    // Its hooks reach the server through the runner: the agent answers.
    await expect.poll(async () => (await own.api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state, { timeout: 30_000 }).toBe("idle");

    // An agent without a terminal runs there too: the server talks to it through the
    // runner, and what it wrote comes back into the server's worktree when its turn ends.
    await demoAcp(own.api);

    const conversation = await own.api.call<{ id: string }>("POST", `/projects/${project.id}/sessions`, {
      worktree_id: worktrees[0]!.id,
      harness: "demo-acp",
      permission_mode: "acceptEdits",
      prompt: "Note the runner",
    });

    await expect.poll(async () => (await own.api.call<{ state: string }>("GET", `/sessions/${conversation.id}`)).state, { timeout: 30_000 }).toBe("idle");
    expect(readFileSync(join(path, "ACP-NOTES.md"), "utf8")).toContain("- Note the runner");
    const chat = await own.api.call<{ items: { kind: string; text?: string }[] }>("GET", `/sessions/${conversation.id}/chat`);
    expect(chat.items.some((i) => i.kind === "assistant" && i.text === "I noted your request in ACP-NOTES.md.")).toBe(true);

    await own.api.call("POST", `/sessions/${conversation.id}/stop`);

    // The runner restarts while its agent works, which ends its turn meanwhile: the hook
    // that says so waits on the machine and comes once the runner is back.
    await own.api.call("POST", `/sessions/${session.id}/prompt`, { text: "slow 6" });
    await expect.poll(async () => (await own.api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("working");
    machine.kill("SIGKILL");
    await expect(p.getByRole("status").filter({ hasText: "Laptop is offline." })).toBeVisible({ timeout: 20_000 });
    // Nobody here knows whether it still thinks.
    await expect(p.getByRole("status", { name: "The agent is working" })).toHaveCount(0);
    await p.waitForTimeout(8_000);
    machine = runner([], home);
    await expect.poll(async () => (await own.api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state, { timeout: 30_000 }).toBe("idle");
    await expect(p.getByRole("status").filter({ hasText: "Laptop is offline." })).toHaveCount(0);

    // Gone: the page says so, and what needs the machine waits for it.
    machine.kill("SIGKILL");
    machine = null;
    await expect(p.getByRole("status").filter({ hasText: "Laptop is offline." })).toBeVisible({ timeout: 20_000 });
    await shot("runner-offline", p);

    // Removed, it can't connect again.
    await p.goto("/account");
    await laptop.getByRole("button", { name: "Remove" }).click();
    await p.getByRole("dialog", { name: "Remove Laptop?" }).getByRole("button", { name: "Remove" }).click();
    await expect(laptop).toHaveCount(0);
  } finally {
    machine?.kill("SIGKILL");
    const tmux = (...args: string[]) => spawnSync("tmux", ["-L", SOCKET, ...args], { env: { ...process.env, TMUX: undefined, TMUX_TMPDIR: home }, encoding: "utf8" });
    const logs = process.env.STITHY_E2E_LOGS;

    // What the agents' terminals on the runner showed, to see why a test failed.
    if (logs) {
      for (const name of tmux("list-sessions", "-F", "#{session_name}").stdout.split("\n").filter(Boolean)) {
        appendFileSync(join(logs, `runner-${process.pid}.log`), `--- ${name}\n${tmux("capture-pane", "-p", "-t", name).stdout}\n`);
      }
    }

    tmux("kill-server");
    await own.close();
    rmSync(home, { recursive: true, force: true });
  }
});
