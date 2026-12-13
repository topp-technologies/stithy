import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

import { expect, isPhone, noWebgl, test } from "./fixtures";
import { makeRepo } from "./repos";

// A project with an .envrc (direnv's, also devenv's): its agents and the
// terminals on its tasks get its environment, loaded once when they start.

const hasDirenv = spawnSync("sh", ["-c", "command -v direnv"]).status === 0;

/** direnv as the runner's account runs it: allowing is kept in its data folder (the run's own). */
function direnv(dir: string, ...args: string[]) {
  const env: NodeJS.ProcessEnv = { ...process.env, XDG_DATA_HOME: process.env.STITHY_E2E_XDG_DATA! };

  for (const key of ["DIRENV_DIR", "DIRENV_FILE", "DIRENV_DIFF", "DIRENV_WATCHES"]) delete env[key];
  const run = spawnSync("direnv", args, { cwd: dir, env, encoding: "utf8" });

  if (run.status !== 0) throw new Error(`direnv ${args.join(" ")}: ${run.stderr}`);
}

type Session = { id: string; worktree_id: string | null };

test("an agent and a terminal in a new worktree get the project's .envrc, loaded once", async ({ page, api, shot }) => {
  test.skip(!hasDirenv, "direnv isn't installed");
  await page.addInitScript(noWebgl);
  const dir = makeRepo(process.env.STITHY_E2E_PROJECTS!, `project-env-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`);
  const loads = `${dir}.loads`;
  writeFileSync(join(dir, ".envrc"), `echo loaded >> "${loads}"\nexport E2E_PROJECT_ENV=from-envrc\nPATH_add bin\n`);
  mkdirSync(join(dir, "bin"));
  writeFileSync(join(dir, "bin", "envcheck"), "#!/bin/sh\necho envcheck-works\n");
  chmodSync(join(dir, "bin", "envcheck"), 0o755);
  spawnSync("git", ["add", "-A"], { cwd: dir });
  spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "direnv"], { cwd: dir });
  // Allowed once in the project, as its developer would. The runner works from this
  // repository of theirs: it finds it by its remote in its folders.
  direnv(dir, "allow", ".");
  spawnSync("git", ["remote", "add", "origin", `https://forge.invalid/${basename(dir)}.git`], { cwd: dir });
  const project = await api.call<{ id: string }>("POST", "/projects", { path: dir });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Use the project's tools" });

  // The agent starts in the task's new worktree: allowed by itself (the same .envrc), loaded for it.
  const session = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hello" });
  const launch = join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`);
  await expect.poll(() => existsSync(launch) && JSON.parse(readFileSync(launch, "utf8")).env?.E2E_PROJECT_ENV, { timeout: 20_000 }).toBe("from-envrc");
  const loadedForAgent = readFileSync(loads, "utf8").split("\n").filter(Boolean).length;

  // A terminal on the task has it too: the tools on PATH, the variables.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Task menu" }).click();
  await page.getByRole("menuitem", { name: "Open a terminal" }).click();
  const screen = page.locator(".xterm-rows");
  await page.locator(".xterm").click();
  await expect(screen).not.toBeEmpty();
  await page.keyboard.type("echo env-$E2E_PROJECT_ENV; envcheck; envcheck");
  await page.keyboard.press("Enter");
  await expect(screen).toContainText("env-from-envrc");
  await expect(screen).toContainText(/envcheck-works[\s\S]*envcheck-works/);
  await shot("project-env-terminal");

  // Loaded once for each: the commands run in them don't load it again.
  expect(readFileSync(loads, "utf8").split("\n").filter(Boolean).length).toBe(loadedForAgent + 1);
});
