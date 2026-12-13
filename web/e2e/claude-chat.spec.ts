import { existsSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "./fixtures";

// Claude Code as a chat: the fake Claude speaks stream-json behind
// the Claude plugin's translator, which `stithyd acp-bridge` runs.

interface Session {
  id: string;
  state: string;
  chat: boolean;
  permission_mode: string | null;
  number: number;
}

test("Claude Code as a chat: it asks through Stithy, the mode decides, a read-only agent can't write", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const main = worktrees.find((w) => w.is_main)!.id;

  const start = (body: { prompt: string; agent?: string }) =>
    api.call<Session>("POST", `/projects/${project.id}/sessions`, { worktree_id: main, harness: "claude", ...body });

  const idle = async (id: string) => {
    await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${id}`)).state, { timeout: 30_000 }).toBe("idle");
  };

  const s = await start({ prompt: "ask touch chat.txt" });
  expect(s.chat).toBe(true);
  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(page.getByRole("button", { name: /^Allow/ }).first()).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: /^Mode:/ })).toHaveText("Mode: Manual");
  await shot("claude-chat");
  await page.getByRole("button", { name: /^Allow/ }).first().click();
  await expect.poll(() => existsSync(join(project.path, "chat.txt")), { timeout: 30_000 }).toBe(true);
  await idle(s.id);
  await expect(log).toContainText("ran touch chat.txt");
  await expect(page.getByRole("button", { name: "Terminal" })).toHaveCount(0);

  // In Auto Stithy allows without asking.
  await api.call("POST", `/sessions/${s.id}/mode`, { mode: "auto" });
  await api.call("POST", `/sessions/${s.id}/prompt`, { text: "ask touch auto.txt" });
  await expect.poll(() => existsSync(join(project.path, "auto.txt")), { timeout: 30_000 }).toBe(true);
  await idle(s.id);

  // A read-only agent's command is turned down by Stithy, even in Auto.
  await api.call("POST", `/library?project=${project.id}`, {
    name: "claude-chat-reader",
    description: "Looks, never touches",
    harness: "claude",
    access: "read_only",
    mode: "auto",
    instructions: "",
    subagents: [],
  });

  const reader = await start({ agent: "claude-chat-reader", prompt: "ask touch read-only.txt" });

  await idle(reader.id);
  expect((await api.call<Session>("GET", `/sessions/${reader.id}`)).permission_mode).toBe("auto");
  expect(existsSync(join(project.path, "read-only.txt"))).toBe(false);
});

test("Claude Code's own questions in a chat outside a task: asked on the session, the answers back to it", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const questions = [
    { question: "Which database?", header: "Database", multiSelect: false, options: [{ label: "Postgres (Recommended)", description: "Robust" }, { label: "SQLite" }] },
    { question: "What should it be called?", header: "Name", multiSelect: false, options: [] },
  ];

  const s = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "claude",
    // No mode answers its questions, Auto neither.
    permission_mode: "auto",
    prompt: `question ${JSON.stringify({ questions })}`,
  });

  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const card = page.getByRole("region", { name: `Agent #${s.number} asks` });
  await expect(card).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText("Needs you:", { exact: true })).toBeVisible();
  // The recommended option is picked.
  await expect(card.getByRole("radio", { name: "Postgres" })).toBeChecked();
  await shot("claude-chat-question");
  await card.getByRole("button", { name: "Next", exact: true }).click();
  await card.getByLabel("Your answer to “What should it be called?”").fill("ledger");
  await card.getByRole("button", { name: "Answer" }).click();
  await expect(card).toBeHidden();
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${s.id}`)).state, { timeout: 30_000 }).toBe("idle");
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("Which database? → Postgres");
  await expect(log).toContainText("What should it be called? → ledger");
});
