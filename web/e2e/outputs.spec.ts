import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { PNG, expect, isPhone, test, toolResult, type ToolArgs } from "./fixtures";

test("an agent attaches a test log and a screenshot; they show in the timeline and as outputs", async ({ page, project, api, shot }) => {
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Fix the layout" });
  const session = await api.call<{ id: string }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hi" });
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");

  // As the agent would, through Stithy's tools with its token.
  const asAgent = async (tool: string, args: ToolArgs) => {
    const launch = JSON.parse(readFileSync(join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`), "utf8"));

    const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${tool}`, {
      headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
      data: args,
    });

    return await toolResult(res);
  };

  const log = await asAgent("add_task_output", { name: "test-log", content: "✔ adds\n✖ divides by zero\n1 passed, 1 failed" });
  expect(log.is_error, log.text).toBe(false);
  // A file in the agent's working directory.
  const { worktree_id } = await api.call<{ worktree_id: string }>("GET", `/sessions/${session.id}`);
  const worktrees = await api.call<{ id: string; path: string }[]>("GET", `/projects/${project.id}/worktrees`);
  writeFileSync(join(worktrees.find((w) => w.id === worktree_id)!.path, "screenshot.png"), PNG);
  const picture = await asAgent("add_task_output", { name: "screenshot", path: "screenshot.png" });
  expect(picture.is_error, picture.text).toBe(false);
  expect(picture.text).toContain("image");
  // Only files in its working directory.
  const outside = await asAgent("add_task_output", { name: "secrets", path: "../../etc/passwd" });
  expect(outside.is_error).toBe(true);

  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const story = page.getByRole("navigation", { name: "Timeline" });
  // Newest on top: now, then the picture, then the log added before it.
  await expect(story.getByRole("button", { name: /Added the test-log/ })).toBeVisible();
  const rows = await story.locator("button:not([aria-pressed])").allInnerTexts();
  const at = (text: string) => rows.findIndex((row) => row.includes(text));
  expect(rows[0]).toContain("now");
  // The time is a line under the steps it belongs to, not a column beside some of them.
  await expect(story.getByTitle(/^The steps above: /).first()).toBeVisible();
  expect(at("Added the screenshot")).toBeGreaterThan(0);
  expect(at("Added the screenshot")).toBeLessThan(at("Added the test-log"));
  await story.getByRole("button", { name: /Added the test-log \(log\)/ }).click();
  const lines = page.locator('pre[aria-label="test-log v1"]');
  await expect(lines).toContainText("divides by zero");
  await expect(lines.locator(".text-danger")).toHaveText("✖ divides by zero");
  await expect(lines.locator(".text-done").first()).toHaveText("✔ adds");
  await shot("output-log");

  await page.getByRole("button", { name: "Later" }).click();
  const img = page.getByRole("img", { name: "screenshot" });
  await expect(img).toBeVisible();
  await expect.poll(() => img.evaluate((el: HTMLImageElement) => el.naturalWidth)).toBe(64);

  // All of them in one place, by kind.
  await page.getByRole("button", { name: /^Back to/ }).click();
  await page.getByRole("tab", { name: "Outputs" }).click();
  const outputs = page.getByRole("list", { name: "Outputs" });
  await expect(outputs.getByRole("listitem")).toHaveCount(2);
  await page.getByRole("group", { name: "Kind" }).getByRole("button", { name: "Pictures" }).click();
  await expect(outputs.getByRole("listitem")).toHaveCount(1);
  await expect(outputs).toContainText("screenshot");
  await shot("outputs");
  await outputs.getByRole("button", { name: /screenshot/ }).click();
  await expect(page.getByRole("img", { name: "screenshot" })).toBeVisible();

  // A version can be deleted, with its step in the timeline.
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Delete screenshot v1?" });
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(async () => (await api.call<unknown[]>("GET", `/tasks/${task.id}/outputs`)).length).toBe(1);
  await expect(page.getByRole("img", { name: "screenshot" })).toHaveCount(0);
});
