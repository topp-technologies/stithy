import { spawnSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { expect, isPhone, test } from "./fixtures";

// Agents run in a bubblewrap sandbox: they change only their worktree, and
// can't read outside the project (here: a file planted in the test run's folder).

interface Session {
  id: string;
  state: string;
  sandboxed: boolean;
  unsandboxed: string | null;
}

test("agents are sandboxed unless the project turns it off", async ({ page, project, api, shot }) => {
  // The runner is on this machine: whether bubblewrap works here.
  test.skip(spawnSync("bwrap", ["--ro-bind", "/", "/", "true"]).status !== 0, "bubblewrap can't sandbox here");
  const outside = dirname(project.path);
  const secret = join(dirname(outside), `secret-${process.pid}.txt`);
  writeFileSync(secret, "TOP SECRET");
  const written = join(outside, `outside-${project.id}.txt`);
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const start = async (prompt: string) => {
    const s = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
      worktree_id: worktrees.find((w) => w.is_main)!.id,
      harness: "claude",
      prompt,
    });

    await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${s.id}`)).state).toBe("idle");

    return api.call<Session>("GET", `/sessions/${s.id}`);
  };

  // Sandboxed: the secret can't be read, writes outside the worktree go nowhere, the worktree is fine.
  const boxed = await start(`run probe: cat ${secret} || echo NOT-READABLE; echo x > ${written}; echo ok > inside.txt`);
  expect(boxed.sandboxed).toBe(true);
  await page.goto(`/p/${project.id}/sessions/${boxed.id}`);
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("NOT-READABLE");
  await expect(page.getByRole("log", { name: "Conversation" })).not.toContainText("TOP SECRET");
  expect(existsSync(written)).toBe(false);
  expect(existsSync(join(project.path, "inside.txt"))).toBe(true);
  // The header says so with a shield, the details panel in words (on phones it sits behind the session's menu).
  const header = page.locator("header").filter({ has: page.getByRole("heading", { level: 1 }) });
  await expect(header.getByTitle(/^Sandboxed:/)).toBeVisible();

  if (!isPhone(page)) await expect(page.getByRole("definition").filter({ hasText: /^Sandboxed$/ })).toBeVisible();
  await shot("sandboxed-session");

  // Turned off for the project: a clear warning, and the agent sees everything.
  await page.goto(`/p/${project.id}/settings#sandbox`);
  const form = page.getByRole("form", { name: "Sandbox" });
  await form.getByRole("checkbox", { name: /Run this project's agents in a sandbox/ }).uncheck();
  await expect(form.getByRole("alert")).toContainText("Not sandboxed");
  await form.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(async () => (await api.call<{ enabled: boolean }>("GET", `/projects/${project.id}/sandbox`)).enabled).toBe(false);
  await shot("sandbox-off");
  const open = await start(`run probe: cat ${secret}`);
  expect([open.sandboxed, open.unsandboxed]).toEqual([false, "project"]);
  await page.goto(`/p/${project.id}/sessions/${open.id}`);
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("TOP SECRET");
  // An amber warning in the header, and why in the details.
  await expect(header.getByTitle(/^Not sandboxed: the project's settings turn the sandbox off/)).toBeVisible();

  if (!isPhone(page)) await expect(page.getByRole("definition").filter({ hasText: "Not sandboxed · off for this project" })).toBeVisible();
  await shot("unsandboxed-session");
});
