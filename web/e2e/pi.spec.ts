import { existsSync } from "node:fs";
import { join } from "node:path";

import { Api, expect, isPhone, test, noWebgl } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { makeRepo } from "./repos";

// Real pi with Stithy's extension, against the fake model of e2e/fake-model.ts
// (no tokens) and an agent dir of the test run's own.

interface Session {
  id: string;
  state: string;
  chat: boolean;
  permission_mode: string | null;
}

test.beforeEach(async ({ page, api }) => {
  // Without WebGL xterm.js renders rows as DOM text the test can read.
  await page.addInitScript(noWebgl);
  const harnesses = await api.call<{ harness: string; installed: boolean }[]>("GET", "/harnesses");
  test.skip(!harnesses.find((h) => h.harness === "pi")?.installed, "pi is not installed");
});

test("pi: plan mode only reads, and switching to default lets it change files", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    terminal: true,
    harness: "pi",
    permission_mode: "plan",
    prompt: "write plan.txt from the plan",
  });

  const get = () => api.call<Session>("GET", `/sessions/${started.id}`);

  const settled = async () => {
    await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("idle");
  };

  await settled();
  expect((await get()).permission_mode).toBe("plan");

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  // Write isn't among its tools in plan mode, and the model is told why.
  await expect(log).toContainText("plan mode note: yes");
  // pi reports its context: the fake model's 1,200 tokens of 100k; and the
  // tokens used so far, from the transcript (the fake model has no price).
  await expect(page.getByRole("list", { name: "Usage" }).getByRole("listitem")).toHaveText([/^Context\s*1%/, /^Used\s*\d+k tokens/]);
  expect(existsSync(join(project.path, "plan.txt"))).toBe(false);

  // Shell commands that change things are blocked too; reading works.
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "run touch made.txt" });
  await expect(log).toContainText("only read-only commands run");
  expect(existsSync(join(project.path, "made.txt"))).toBe(false);
  await settled();

  const chip = page.getByRole("button", { name: /^Mode:/ });
  await expect(chip).toHaveText("Mode: Plan");
  await chip.click();
  const menu = page.getByRole("menu", { name: "Mode" });
  await expect(menu.getByRole("menuitemradio")).toHaveText([/Default/, /Plan/]);
  await shot("pi-mode-picker");
  await menu.getByRole("menuitemradio", { name: /Default/ }).click();
  await expect(chip).toHaveText("Mode: Default");
  expect((await get()).permission_mode).toBe("default");

  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "write plan.txt carried out" });
  await expect.poll(() => existsSync(join(project.path, "plan.txt")), { timeout: 30_000 }).toBe(true);
  await settled();
  await expect(log).toContainText("plan mode note: no");

  // And back: the extension follows each switch.
  await api.call("POST", `/sessions/${started.id}/mode`, { mode: "plan" });
  expect((await get()).permission_mode).toBe("plan");
  await page.getByRole("button", { name: "Terminal" }).click();
  await expect(page.locator(".xterm-rows")).toContainText("plan mode");
});

test("pi as a chat: it asks through Stithy, plans in Plan, and a read-only agent can't write", async ({ page, project, api, shot }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);
  const main = worktrees.find((w) => w.is_main)!.id;

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: main,
    harness: "pi",
    prompt: "run touch chat.txt",
  });

  const get = () => api.call<Session>("GET", `/sessions/${started.id}`);

  const settled = async () => {
    await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("idle");
  };

  expect((await get()).chat).toBe(true);
  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(page.getByRole("button", { name: /^Mode:/ })).toHaveText("Mode: Manual");
  // pi asks through Stithy's extension and translator; Stithy asks you.
  await expect(page.getByRole("button", { name: /^Allow/ }).first()).toBeVisible({ timeout: 45_000 });
  await shot("pi-chat");
  await page.getByRole("button", { name: /^Allow/ }).first().click();
  await expect.poll(() => existsSync(join(project.path, "chat.txt")), { timeout: 30_000 }).toBe(true);
  await settled();
  await expect(log).toContainText("touch chat.txt");
  await expect(page.getByRole("button", { name: "Terminal" })).toHaveCount(0);

  // Plan puts pi in its own plan mode: no writing tools, and the model is told.
  await api.call("POST", `/sessions/${started.id}/mode`, { mode: "plan" });
  expect((await get()).permission_mode).toBe("plan");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "write plan.txt from the plan" });
  await settled();
  await expect(log).toContainText("plan mode note: yes");
  expect(existsSync(join(project.path, "plan.txt"))).toBe(false);

  // A read-only agent's writing command is turned down, even in Auto.
  await api.call("POST", `/library?project=${project.id}`, {
    name: "pi-chat-reader",
    description: "Looks, never touches",
    harness: "pi",
    access: "read_only",
    mode: "auto",
    instructions: "",
    subagents: [],
  });

  const reader = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: main,
    harness: "pi",
    agent: "pi-chat-reader",
    prompt: "run touch read-only.txt",
  });

  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${reader.id}`)).state, { timeout: 30_000 }).toBe("idle");
  expect((await api.call<Session>("GET", `/sessions/${reader.id}`)).permission_mode).toBe("auto");
  expect(existsSync(join(project.path, "read-only.txt"))).toBe(false);
});

test("pi: a cut-off answer shows in the chat, and the agent waits for Continue", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    terminal: true,
    harness: "pi",
    prompt: "cut off",
  });

  const get = () => api.call<Session & { activity: string | null }>("GET", `/sessions/${started.id}`);
  await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("waiting");
  expect((await get()).activity).toBe("Cut off at the model's output limit");

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("Let me think about whether the export should");
  await expect(log).toContainText("Cut off: the model reached its output limit");
  await expect(page.getByText("Needs you: Cut off at the model's output limit")).toBeVisible();

  await page.getByRole("button", { name: "Continue" }).click();
  await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("idle");
  await expect(page.getByText(/^Needs you:/)).toBeHidden();
});

test("pi: an agent the usage limit stops continues at the reset, unless told not to", async ({ page, project, api }) => {
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    terminal: true,
    harness: "pi",
    prompt: "usage limit",
  });

  const get = () => api.call<Session & { activity: string | null; resume_at: number | null }>("GET", `/sessions/${started.id}`);
  // pi tries again a few times first.
  await expect.poll(async () => (await get()).state, { timeout: 90_000 }).toBe("waiting");
  const waiting = await get();
  expect(waiting.activity).toBe("Usage limit reached");
  // The reset the error named (an hour on), and a minute to be sure.
  const hour = Date.now() / 1000 + 3600;
  expect(waiting.resume_at).toBeGreaterThan(hour - 120);
  expect(waiting.resume_at).toBeLessThan(hour + 120);

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  await expect(page.getByText(/^Usage limit reached\. It continues on its own at (\p{L}+ )?\d/u)).toBeVisible();

  await page.getByRole("button", { name: "Don't continue" }).click();
  await expect(page.getByText("Needs you: Usage limit reached")).toBeVisible();
  expect((await get()).resume_at).toBeNull();

  await page.getByRole("button", { name: "Continue" }).click();
  await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("idle");
});

test("pi: a read-only library agent can't change files, whatever its mode", async ({ page, project, api }) => {
  await api.call("POST", `/library?project=${project.id}`, {
    name: "pi-reader",
    description: "Looks, never touches",
    harness: "pi",
    access: "read_only",
    instructions: "",
    subagents: [],
  });
  const worktrees = await api.call<{ id: string; is_main: boolean }[]>("GET", `/projects/${project.id}/worktrees`);

  const started = await api.call<Session>("POST", `/projects/${project.id}/sessions`, {
    worktree_id: worktrees.find((w) => w.is_main)!.id,
    terminal: true,
    harness: "claude",
    agent: "pi-reader",
    prompt: "run touch made.txt",
  });

  const get = () => api.call<Session & { harness: string; agent: string | null }>("GET", `/sessions/${started.id}`);

  const settled = async () => {
    await expect.poll(async () => (await get()).state, { timeout: 30_000 }).toBe("idle");
  };

  await settled();
  expect((await get()).harness).toBe("pi");
  expect((await get()).agent).toBe("pi-reader");

  await page.goto(`/p/${project.id}/sessions/${started.id}`);
  const log = page.getByRole("log", { name: "Conversation" });
  await expect(log).toContainText("This agent is read-only: only read-only commands run");
  expect(existsSync(join(project.path, "made.txt"))).toBe(false);

  // Default mode doesn't lift it: pi has no write tool in this session.
  expect((await get()).permission_mode).toBe("default");
  await api.call("POST", `/sessions/${started.id}/prompt`, { text: "write ro.txt nope" });
  await settled();
  await expect(log).toContainText(/Tool write not found|read-only/);
  expect(existsSync(join(project.path, "ro.txt"))).toBe(false);
});

// The other tests run pi as it comes. This one runs the user's own wrapper
// with its extensions, as Stithy does outside the tests: compiling many
// extensions made every start in the sandbox take minutes, until the compile
// caches were kept between sessions.
test("pi: the user's wrapper with its extensions starts quickly once it has started once", async ({ browser, page }) => {
  const plain = process.env.STITHY_E2E_PLAIN_PI;
  test.skip(!plain, "pi on PATH is not a wrapper that adds extensions");
  test.skip(isPhone(page), "the same on phones");
  test.setTimeout(360_000);

  const own = await ownDaemon(browser, page, (base) => ({
    PATH: (base.PATH ?? "").split(":").filter((dir) => dir !== plain).join(":"),
  }));

  try {
    const harnesses = await own.api.call<{ harness: string; path: string | null }[]>("GET", "/harnesses");
    expect(harnesses.find((h) => h.harness === "pi")?.path).not.toBe(`${plain}/pi`);

    const project = await own.api.call<{ id: string }>("POST", "/projects", {
      path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `wrapped-pi-${process.pid}`),
    });

    const start = async (api: Api) => {
      const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Start pi" });
      const started = await api.call<Session>("POST", `/tasks/${task.id}/sessions`, { harness: "pi", prompt: "hello" });
      const t0 = Date.now();
      await expect
        .poll(async () => (await api.call<Session>("GET", `/sessions/${started.id}`)).state, { timeout: 240_000 })
        .toBe("idle");
      await api.call("POST", `/sessions/${started.id}/stop`);

      return Date.now() - t0;
    };

    // The first start fills the caches; it may take minutes.
    await start(own.api);
    expect(await start(own.api), "the second start, in ms").toBeLessThan(45_000);
  } finally {
    await own.close();
  }
});
