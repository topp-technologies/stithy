import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { choose, expect, test } from "./fixtures";

// Ready-made agents, picked when a session starts. They are global, so the
// test names its own and deletes it at the end. The fake Claude Code records
// how it was started in the run's own config dir.

interface Session {
  id: string;
  state: string;
}

const claudeConfig = () => process.env.STITHY_E2E_CLAUDE_CONFIG!;

test("a read-only reviewer agent", async ({ page, project, api, shot }) => {
  const name = `reviewer-${Date.now().toString(36)}`;

  await page.goto("/settings/agents");
  await page.getByRole("button", { name: "New agent", exact: true }).click();
  const agent = page.getByRole("dialog", { name: "New agent" });
  await agent.getByLabel("Name", { exact: true }).fill(name);
  await agent.getByLabel("Description").fill("Reviews changes");
  await agent.getByRole("radio", { name: /Read only/ }).check();
  await agent.getByLabel("Instructions (Markdown)").fill("Write British English. Your access is read-only.");
  await agent.getByRole("button", { name: "Add agent" }).click();
  await expect(agent).toBeHidden();
  const row = page.getByRole("list", { name: "Agents" }).getByRole("listitem").filter({ hasText: name });
  await expect(row).toContainText("read only");
  await shot("library-agents");

  // A session started as the agent gets its instructions and access.
  await page.goto(`/p/${project.id}/sessions`);
  await page.getByRole("button", { name: "New session" }).first().click();
  const start = page.getByRole("dialog", { name: "New session" });
  await choose(start.getByLabel("Agent"), `${name} · Claude Code · read only`);
  await expect(start.getByText(/Read only: Stithy blocks changes to files/)).toBeVisible();
  await start.getByLabel("Prompt (optional)").fill("write notes.txt hello");
  await shot("library-new-session");
  await start.getByRole("button", { name: "Start session" }).click();
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/);
  const sessionId = page.url().split("/").pop()!;
  await expect.poll(async () => (await api.call<Session>("GET", `/sessions/${sessionId}`)).state).toBe("idle");

  // SAFETY: the fake Claude writes its launch (args and environment) to this file.
  const launch = JSON.parse(readFileSync(join(claudeConfig(), "launches", `${sessionId}.json`), "utf8")) as {
    args: string[];
    env: Record<string, string>;
    instructions: string;
  };

  const arg = (flag: string) => launch.args[launch.args.indexOf(flag) + 1]!;
  expect(launch.args).not.toContain("--plugin-dir");
  expect(JSON.parse(arg("--settings")).permissions.deny).toContain("Write");
  expect(launch.instructions).toContain("Write British English.");

  // Claude's hook reply, through Stithy, refused the write.
  await expect(page.getByRole("log", { name: "Conversation" })).toContainText("Blocked: This agent is read-only");
  expect(existsSync(join(project.path, "notes.txt"))).toBe(false);
  expect((await api.call<{ agent: string | null }>("GET", `/sessions/${sessionId}`)).agent).toBe(name);

  // An agent of any harness hands work to it as its sub-agent.
  const lead = `lead-${Date.now().toString(36)}`;

  await page.goto("/settings/agents");
  await page.getByRole("button", { name: "New agent", exact: true }).click();
  await agent.getByLabel("Name", { exact: true }).fill(lead);
  await choose(agent.getByLabel("Harness", { exact: true }), "pi");
  await agent.getByRole("group", { name: "Sub-agents it can hand work to" }).getByRole("checkbox", { name }).check();
  await agent.getByRole("button", { name: "Add agent" }).click();
  await expect(agent).toBeHidden();
  const leadRow = page.getByRole("list", { name: "Agents" }).getByRole("listitem").filter({ hasText: lead });
  await expect(leadRow).toContainText("1 sub-agent");
  await page.getByRole("button", { name: `Delete ${lead}` }).click();
  await page.getByRole("dialog", { name: `Delete the agent “${lead}”?` }).getByRole("button", { name: "Delete" }).click();
  await expect(leadRow).toBeHidden();

  await page.getByRole("button", { name: `Delete ${name}` }).click();
  await page.getByRole("dialog", { name: `Delete the agent “${name}”?` }).getByRole("button", { name: "Delete" }).click();
  await expect(row).toBeHidden();
});
