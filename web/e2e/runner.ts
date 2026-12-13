import { spawn, spawnSync } from "node:child_process";
import { createWriteStream, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { APIRequestContext } from "@playwright/test";

import type { RunnerInfo } from "../src/gen/RunnerInfo";

import { e2eEnv } from "./env";

// Stithy runs agents only on runners: every test daemon gets one for each
// person whose agents run, paired with `stithyd runner code` and started as
// `stithyd runner connect`, as a service would.

export interface Runner {
  /** Stops it at once. */
  stop: () => void;
}

/**
 * Pairs a runner with `username` on the daemon at `url` (whose environment
 * is `env`) and starts it, its files in `dir`. Its agents get `env` too: the
 * fake harnesses on PATH, the run's own agent folders. Resolves once the
 * daemon has it online.
 */
export async function startRunner(opts: {
  stithyd: string;
  env: NodeJS.ProcessEnv;
  url: string;
  username: string;
  dir: string;
  /** The tmux socket its agents run on. */
  socket: string;
  /** Signed in as an admin or as `username`: asks the daemon whether it is online. */
  api: APIRequestContext;
}): Promise<Runner> {
  const { stithyd, env, url, username, dir, socket, api } = opts;
  const name = `${username}'s runner`;

  const online = async () => {
    const all = (await api.get("/api/runners/all")).ok() ? "/api/runners/all" : "/api/runners";
    // SAFETY: both answer RunnerInfo[] (crates/stithyd/src/http/routes/runners.rs).
    const runners = (await (await api.get(all)).json()) as RunnerInfo[];

    return runners.some((r) => r.name === name && r.online);
  };

  mkdirSync(dir, { recursive: true });
  const code = spawnSync(stithyd, ["runner", "code", "--user", username], { env, encoding: "utf8" });

  if (code.status !== 0) throw new Error(`stithyd runner code failed: ${code.error ?? code.stderr}`);

  const settings = join(dir, "runner.toml");
  // Task terminals: a plain shell, not the developer's own with its plugins. The test
  // projects are its person's own repositories: one with a remote is used where it is.
  const folders = env.STITHY_ALLOWED_PROJECT_ROOTS ?? "[]";

  writeFileSync(settings, `data_dir = ${JSON.stringify(join(dir, "data"))}\nshell = "/bin/sh"\nfolders = ${folders}\n`);

  const log = createWriteStream(join(dir, "runner.log"));

  const runner = spawn(stithyd, ["runner", "connect", url, "--code", code.stdout.trim(), "--name", name, "--settings", settings], {
    env: { ...env, STITHY_RUNNER_TMUX_SOCKET: socket, TMUX: undefined },
    stdio: ["ignore", "pipe", "pipe"],
  });

  runner.stdout.pipe(log);
  runner.stderr.pipe(log);

  for (let i = 0; !(await online()); i++) {
    if (runner.exitCode !== null) throw new Error(`the runner ended (${runner.exitCode}); see ${join(dir, "runner.log")}`);

    if (i === 150) throw new Error(`the runner didn't come online; see ${join(dir, "runner.log")}`);

    await new Promise((done) => setTimeout(done, 100));
  }

  return {
    stop: () => {
      runner.kill("SIGKILL");
      spawnSync("tmux", ["-L", socket, "kill-server"], { env: { ...env, TMUX: undefined }, stdio: "ignore" });
    },
  };
}

/**
 * A runner for a person a test made on the shared daemon: started like the
 * admin's, its files in a folder of its own. Stop it when the test ends.
 */
export function runnerFor(username: string, api: APIRequestContext): Promise<Runner> {
  // SAFETY: global-setup wrote this file with these fields, for the tests' own daemons.
  const { stithyd, env } = JSON.parse(readFileSync(process.env.STITHY_E2E_DAEMON!, "utf8")) as { stithyd: string; env: NodeJS.ProcessEnv };

  return startRunner({
    stithyd,
    env,
    url: e2eEnv("URL"),
    username,
    dir: mkdtempSync(join(tmpdir(), "stithy-runner-")),
    socket: `stithy-e2e-${username}`.slice(0, 60),
    api,
  });
}
