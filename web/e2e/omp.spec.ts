import { existsSync } from "node:fs";
import { join } from "node:path";

import { expect, test, noWebgl } from "./fixtures";
import type { JsonObject } from "../src/parse";

// Real Oh My Pi with Stithy's omp extension, against the fake model of
// e2e/fake-model.ts (no tokens) and an agent dir of the test run's own.

interface Session {
  id: string;
  chat: boolean;
  state: string;
  activity: string | null;
  permission_mode: string | null;
  harness: string;
  agent: string | null;
}

test.beforeEach(async ({ page, api }) => {
  // Without WebGL xterm.js renders rows as DOM text the test can read.
  await page.addInitScript(noWebgl);
  const harnesses = await api.call<{ harness: string; installed: boolean }[]>("GET", "/harnesses");
  test.skip(!harnesses.find((h) => h.harness === "omp")?.installed, "Oh My Pi is not installed");
});

async function start(api: import("./fixtures").Api, projectId: string, body: JsonObject) {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${projectId}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${projectId}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    harness: "omp",
    // These run in its terminal; a chat is the default.
    terminal: true,
    ...body,
  });

  const get = () => api.call<Session>("GET", `/sessions/${started.id}`);

  const settled = async () => {
    await expect.poll(async () => (await get()).state, { timeout: 45_000 }).toBe("idle");
  };

  return { id: started.id, get, settled };
}

test("omp: Plan only reads from the first turn, and Edits lets it write", async ({ page, project, api, shot }) => {
  const s = await start(api, project.id, { permission_mode: "plan", prompt: "write plan.txt from the plan" });
  await s.settled();
  expect((await s.get()).permission_mode).toBe("plan");

  // The write was blocked, and the model told why. (omp's own plan mode may
  // prompt the fake model for more turns; the chat folds those.)
  const blocked = async () => {
    const chat = await api.call<{ items: { kind: string; output?: string | null }[] }>("GET", `/sessions/${s.id}/chat`);

    return chat.items.some((i) => i.kind === "tool" && !!i.output?.includes("Plan mode: changes are off"));
  };

  await expect.poll(blocked, { timeout: 15_000 }).toBe(true);

  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  // omp reports its context, of the fake model's 100k (how many tokens a call counts depends on omp's version).
  await expect(page.getByRole("list", { name: "Usage" }).getByRole("listitem")).toHaveText([/^Context\s*\d+%/, /^Used\s*\d+k tokens/]);
  await expect(page.getByRole("list", { name: "Usage" }).getByRole("listitem").first()).toHaveAttribute("title", /^[\d,.]+k? of 100k tokens in the context$/);
  expect(existsSync(join(project.path, "plan.txt"))).toBe(false);

  const chip = page.getByRole("button", { name: /^Mode:/ });
  await expect(chip).toHaveText("Mode: Plan");
  await chip.click();
  const menu = page.getByRole("menu", { name: "Mode" });
  await expect(menu.getByRole("menuitemradio")).toHaveText([/^Ask/, /^Edits/, /^Plan(?! \+)/, /^Plan \+ review/, /^Yolo/]);
  await shot("omp-mode-picker");
  await menu.getByRole("menuitemradio", { name: /^Edits/ }).click();
  await expect(chip).toHaveText("Mode: Edits");
  expect((await s.get()).permission_mode).toBe("write");

  await api.call("POST", `/sessions/${s.id}/prompt`, { text: "write plan.txt carried out" });
  await expect.poll(() => existsSync(join(project.path, "plan.txt")), { timeout: 30_000 }).toBe(true);
  await s.settled();
  await expect(log).toContainText("plan mode note: no");
});

test("omp: in Ask mode a command waits for Allow, from the web", async ({ page, project, api, shot }) => {
  const s = await start(api, project.id, { permission_mode: "always-ask", prompt: "run touch made.txt" });
  await expect.poll(async () => (await s.get()).state, { timeout: 45_000 }).toBe("waiting");
  expect((await s.get()).activity).toBe("Permission: bash: touch made.txt");

  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const allow = page.getByRole("button", { name: "Allow once" });
  await expect(allow).toBeVisible();
  await shot("omp-permission");
  expect(existsSync(join(project.path, "made.txt"))).toBe(false);
  await allow.click();
  await expect.poll(() => existsSync(join(project.path, "made.txt")), { timeout: 30_000 }).toBe(true);
  await s.settled();

  // Deny: Escape in omp's prompt.
  await api.call("POST", `/sessions/${s.id}/prompt`, { text: "run touch denied.txt" });
  await expect.poll(async () => (await s.get()).state, { timeout: 30_000 }).toBe("waiting");
  await page.getByRole("button", { name: "Deny" }).click();
  await s.settled();
  expect(existsSync(join(project.path, "denied.txt"))).toBe(false);
});

test("omp: a read-only library agent can't change files, whatever its mode", async ({ page, project, api }) => {
  await api.call("POST", `/library?project=${project.id}`, {
    name: "omp-reader",
    description: "Looks, never touches",
    harness: "omp",
    access: "read_only",
    mode: "yolo",
    instructions: "",
    subagents: [],
  });
  const s = await start(api, project.id, { harness: "claude", agent: "omp-reader", prompt: "run touch made.txt" });
  await s.settled();
  expect((await s.get()).harness).toBe("omp");

  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("This agent is read-only: only read-only commands run");
  expect(existsSync(join(project.path, "made.txt"))).toBe(false);
  await api.call("POST", `/sessions/${s.id}/prompt`, { text: "write ro.txt nope" });
  await s.settled();
  expect(existsSync(join(project.path, "ro.txt"))).toBe(false);
});

test("omp as a chat: no terminal, Stithy's modes, and the read-only check", async ({ page, project, api, shot }) => {
  const s = await start(api, project.id, { terminal: false, prompt: "run touch chat.txt" });
  expect((await s.get()).chat).toBe(true);
  await page.goto(`/p/${project.id}/sessions/${s.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  const chip = page.getByRole("button", { name: /^Mode:/ });
  await expect(chip).toHaveText("Mode: Manual");
  // It asks over ACP, and Stithy asks you.
  await expect(page.getByRole("button", { name: /^Allow/ }).first()).toBeVisible({ timeout: 45_000 });
  await shot("omp-chat");
  await page.getByRole("button", { name: /^Allow/ }).first().click();
  await expect.poll(() => existsSync(join(project.path, "chat.txt")), { timeout: 30_000 }).toBe(true);
  await s.settled();
  await expect(page.getByRole("button", { name: "Terminal" })).toHaveCount(0);
  await expect(log).toContainText("touch chat.txt");

  // A read-only agent's writing command is turned down by Stithy, even in Auto.
  await api.call("POST", `/library?project=${project.id}`, {
    name: "omp-chat-reader",
    description: "Looks, never touches",
    harness: "omp",
    access: "read_only",
    mode: "auto",
    instructions: "",
    subagents: [],
  });
  const reader = await start(api, project.id, { terminal: false, agent: "omp-chat-reader", prompt: "run touch read-only.txt" });
  await reader.settled();
  expect((await reader.get()).permission_mode).toBe("auto");
  expect(existsSync(join(project.path, "read-only.txt"))).toBe(false);
});
