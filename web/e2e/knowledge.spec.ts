import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";

import type { FrameLocator, Locator, Page } from "@playwright/test";

import { expect, isPhone, test, toolResult, type Api, type RequestBody, type ToolArgs } from "./fixtures";
import { git } from "./repos";

// Knowledge is a plugin that comes with Stithy: its pages are frames, its API is its WebAssembly's.

/** The knowledge plugin's frame on the page (its page, a task's tab, its settings). */
const knowledge = (page: Page): FrameLocator => page.frameLocator('iframe[title="Knowledge, a view of Knowledge"]');

/** Its page of the project's entries; `at`: what it shows (`show=all`, "K3"). */
async function openKnowledge(page: Page, projectId: string, at?: string) {
  await page.goto(`/p/${projectId}/views/knowledge/entries${at ? `?at=${encodeURIComponent(at)}` : ""}`);

  return knowledge(page);
}

/** The plugin's API, as the person signed in: what its views ask. */
async function kApi<T>(api: Api, projectId: string, method: string, path: string, body?: RequestBody): Promise<T> {
  return await api.call<T>("POST", "/plugins/knowledge/call", { project: projectId, view: "entries", name: "api", args: { method, path: `/projects/${projectId}/knowledge${path}`, body: body ?? null } });
}

/** Picks an option of a select in the frame (its list opens in the frame). */
async function chooseIn(frame: FrameLocator, field: Locator, option: string) {
  await field.click();
  await frame.getByRole("listbox").getByRole("option", { name: option, exact: true }).click();
}

/** A task with a running (fake) agent, and Stithy's tools as that agent. */
async function taskWithAgent(page: Page, api: Api, projectId: string, title: string) {
  const task = await api.call<{ id: string; number: number }>("POST", `/projects/${projectId}/tasks`, { title });
  const session = await api.call<{ id: string }>("POST", `/tasks/${task.id}/sessions`, { harness: "claude", prompt: "hi" });
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/sessions/${session.id}`)).state).toBe("idle");
  const launch = JSON.parse(readFileSync(join(process.env.STITHY_E2E_CLAUDE_CONFIG!, "launches", `${session.id}.json`), "utf8"));

  const asAgent = async (tool: string, args: ToolArgs) => {
    const res = await page.request.post(`${launch.env.STITHY_AGENT_URL}/tools/${tool}`, {
      headers: { "x-stithy-hook-token": launch.env.STITHY_HOOK_TOKEN },
      data: args,
    });

    return await toolResult(res);
  };

  // What Stithy told the agent at its start (the fake Claude keeps it, from its command line or its chat).
  const told = (): string => launch.instructions ?? "";

  return { task, asAgent, told };
}

test("an agent proposes knowledge with its source; once accepted, another task's agent starts with it", async ({ page, project, api, shot }) => {
  const first = await taskWithAgent(page, api, project.id, "Greet people");
  expect(first.told()).toContain("It has none yet.");

  // Without a source it is sent back; with one, it waits for review.
  const bare = await first.asAgent("knowledge_propose", { title: "greet() says hello", body: "It greets by name.", category: "Architecture", sources: [] });
  expect(bare.is_error).toBe(true);
  expect(bare.text).toContain("Name where it came from");

  const saved = await first.asAgent("knowledge_propose", {
    title: "greet() greets by name with an exclamation mark",
    body: "`greet(name)` in greet.py returns `Hello, <name>!`.",
    category: "architecture",
    tags: ["greeting"],
    sources: [{ kind: "code", ref: "greet.py:1-2", quote: 'return f"Hello, {name}!"' }],
  });

  expect(saved.text).toContain("Saved as K1.");


  let k = await openKnowledge(page, project.id);

  // The top bar counts what waits (on a phone, the page's tab does).
  if (!isPhone(page)) await expect(page.getByRole("navigation", { name: "Applications" }).getByRole("link", { name: /Knowledge/ })).toContainText("1");
  await expect(k.getByRole("tab", { name: "To review (1)" })).toHaveAttribute("aria-selected", "true");
  const entry = k.getByRole("listitem", { name: /^K1 greet\(\) greets by name/ });
  await expect(entry.getByText("To review")).toBeVisible();
  await expect(entry.getByRole("list", { name: "Sources" })).toContainText("greet.py:1-2");
  // Pinned to the commit it was read at, with the words it rests on.
  await expect(entry.getByRole("list", { name: "Sources" })).toContainText(/@[0-9a-f]{8}/);
  await expect(entry.getByRole("list", { name: "Sources" })).toContainText('return f"Hello, {name}!"');
  await expect(entry).toContainText("#1");
  await shot("knowledge-review");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

  // Another task's agent doesn't see it before it is accepted.
  const second = await taskWithAgent(page, api, project.id, "Say goodbye");
  expect(second.told()).toContain("It has none yet.");
  expect((await second.asAgent("knowledge_get", { numbers: [1] })).is_error).toBe(true);

  await entry.getByRole("button", { name: "Accept" }).click();
  await expect(k.getByText("Nothing to review")).toBeVisible();
  await k.getByRole("tab", { name: "Accepted" }).click();
  await expect(k.getByRole("listitem", { name: /^K1 / }).getByText("To review")).toHaveCount(0);

  // Accepted, the next agent starts with it in its list and reads it in full.
  const third = await taskWithAgent(page, api, project.id, "Greet in French");
  expect(third.told()).toContain("- K1 greet() greets by name with an exclamation mark (Architecture; greeting)");
  const read = await third.asAgent("knowledge_get", { numbers: [1] });
  expect(read.text).toContain("State: accepted");

  // The task it was learned on lists it in its details (no tab of its own); all of it opens in a dialog.
  await page.goto(`/p/${project.id}/tasks/${first.task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
  await expect(page.getByRole("tab", { name: /^Knowledge/ })).toHaveCount(0);
  const details = page.locator('iframe[title="Knowledge, a view of Knowledge"]').locator("visible=true").contentFrame();
  const learned = details.getByRole("list", { name: "Learned on this task" });
  await expect(learned).toContainText("K1");
  await shot("knowledge-task-details");
  await learned.getByRole("button", { name: /^K1/ }).click();
  const all = page.getByRole("dialog", { name: "Knowledge of this task" }).frameLocator('iframe[title="Knowledge of this task, a view of Knowledge"]');
  await expect(all.getByRole("listitem", { name: /^K1 / })).toBeVisible();
  // Padded as Stithy's dialogs: the entry keeps clear of the frame's edge.
  const inDialog = await all.getByRole("listitem", { name: /^K1 / }).boundingBox();
  const dialogFrame = await page.locator('iframe[title="Knowledge of this task, a view of Knowledge"]').boundingBox();
  expect(inDialog!.x - dialogFrame!.x).toBeGreaterThanOrEqual(16);
  // It lists what its agents read.
  await all.getByText("What its agents read").click();
  await expect(all.getByText(/Nothing yet\.|MCP tool|Page|File/).first()).toBeVisible();

  // A person's own entry is accepted at once, with them as its source.
  k = await openKnowledge(page, project.id);
  // In the bar above the page, as Stithy's own buttons.
  await page.getByRole("button", { name: "Add", exact: true }).click();
  const dialog = k.getByRole("dialog", { name: "Add knowledge" });
  await dialog.getByLabel("Title").fill("Releases go out on Thursdays");
  await dialog.getByLabel("Text").fill("Nothing is merged to main on Thursday afternoons.");
  await chooseIn(k, dialog.getByLabel("Category"), "Convention");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  const mine = k.getByRole("listitem", { name: /^K2 Releases go out on Thursdays/ });
  await expect(mine).toBeVisible();
  await expect(mine.getByRole("list", { name: "Sources" })).toContainText(/\w/);

  // Searching finds it by the start of a word.
  await k.getByRole("searchbox", { name: "Search knowledge" }).fill("thursd");
  await expect(k.getByRole("listitem", { name: /^K\d/ })).toHaveCount(1);
  await shot("knowledge");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
});

test("the guidelines and categories are the project's, and agents are held to them", async ({ page, project, api }) => {
  await page.goto(`/p/${project.id}/settings`);
  const form = knowledge(page).getByRole("form", { name: "Knowledge" });
  await form.getByLabel("Longest text an agent proposes").fill("120");
  await form.getByLabel("Guidelines for agents").fill("One sentence, in the present tense.");
  // Budget's frame above grows once it loads and may push this one out of view, where
  // the browser doesn't draw a frame from another origin and a click waits for it forever.
  await page.locator('iframe[title="Knowledge, a view of Knowledge"]').evaluate((f) => f.scrollIntoView({ block: "end" }));
  await form.getByRole("button", { name: "Save" }).click();
  // Saved, not only on its way: the agent's start reads it.
  await expect(form.getByRole("status")).toHaveText("Saved.");

  const { asAgent, told } = await taskWithAgent(page, api, project.id, "Tidy the README");
  expect(told()).toContain("Write it so: One sentence, in the present tense. At most 120 characters.");

  const long = await asAgent("knowledge_propose", {
    title: "The README is short",
    body: "x".repeat(121),
    category: "Convention",
    sources: [{ kind: "code", ref: "README.md" }],
  });

  expect(long.is_error).toBe(true);
  expect(long.text).toContain("the project allows 120");
});

test("a source that changed marks the entry out of date, shows what changed, and a person says whether it holds", async ({ page, project, api, shot }) => {
  const { asAgent } = await taskWithAgent(page, api, project.id, "Greet people");

  const saved = await asAgent("knowledge_propose", {
    title: "greet() says Hello",
    body: "`greet(name)` in greet.py returns `Hello, <name>!`.",
    category: "Architecture",
    sources: [{ kind: "code", ref: "greet.py:1-2" }],
  });

  expect(saved.text).toContain("Saved as K1.");

  const [k1] = (await kApi<{ entries: { id: string }[] }>(api, project.id, "GET", "")).entries;
  await kApi(api, project.id, "POST", "/review", { ids: [k1!.id], accept: true });
  // The cited lines are captured after the entry is saved: done before the page opens, whose live updates start a moment later.
  await expect
    .poll(async () => (await kApi<{ entries: { sources: { check: string | null }[] }[] }>(api, project.id, "GET", "")).entries[0]?.sources[0]?.check)
    .toBe("fresh");
  const k = await openKnowledge(page, project.id);
  const entry = k.getByRole("listitem", { name: /^K1 / });
  const sources = entry.getByRole("list", { name: "Sources" });
  // Stithy found the cited lines on the base branch: they can be checked from now on.
  await expect(sources.getByText("Unchanged")).toBeAttached();
  await expect(k.getByRole("tab", { name: /Out of date/ })).toHaveCount(0);

  // The code changes on main; checking the sources finds it, no agent needed.
  writeFileSync(`${project.path}/greet.py`, 'def greet(name):\n    return f"Hi, {name}!"\n');
  git(project.path, "commit", "-qam", "Say hi");
  await entry.getByRole("button", { name: "Check K1's sources now" }).click();
  await expect(entry.getByText("Out of date", { exact: true })).toBeVisible();
  await expect(k.getByRole("tab", { name: "Out of date (1)" })).toBeVisible();
  await sources.getByRole("button", { name: "Show the change" }).click();
  const change = sources.getByLabel("What changed");
  await expect(change).toContainText('− return f"Hello, {name}!"');
  await expect(change).toContainText('+ return f"Hi, {name}!"');
  await shot("knowledge-out-of-date");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

  // The agents are told so.
  const read = await asAgent("knowledge_get", { numbers: [1] });
  expect(read.text).toContain("⚠ Changed since the entry was written");

  // An agent can be asked to recheck it: the session's prompt is written for you.
  await entry.getByRole("button", { name: "Recheck with an agent" }).click();
  const dialog = page.getByRole("dialog", { name: "New session" });
  await expect(dialog.getByLabel("Prompt (optional)")).toHaveValue(/Check whether K1 .* replaces: 1/);
  await dialog.getByRole("button", { name: "Cancel" }).click();

  // It still holds: the source is taken as it is now.
  await entry.getByRole("button", { name: "Still true" }).click();
  await expect(entry.getByText("Out of date", { exact: true })).toHaveCount(0);
  await expect(sources.getByText("Unchanged")).toBeAttached();
});

test("an agent disputes an entry, a person settles it, and topics and labels group and close entries", async ({ page, project, api, shot }) => {
  const { asAgent, task } = await taskWithAgent(page, api, project.id, "Limit logins");

  for (const title of ["Five logins a minute per address", "Ten logins a minute per address"]) {
    await kApi(api, project.id, "POST", "", { title, body: "Checked by the rate limiter.", category: "Requirement", topic: "login", sources: [] });
  }

  const noted = await asAgent("knowledge_dispute", { number: 1, against: 2, reason: "The rate limiter in auth.rs allows ten." });
  expect(noted.text).toContain("K1 is marked as disputed");

  let k = await openKnowledge(page, project.id);
  await k.getByRole("tab", { name: "Disputed (2)" }).click();
  const k1 = k.getByRole("listitem", { name: /^K1 / });
  await expect(k1.getByText("Disputed", { exact: true })).toBeVisible();
  await expect(k1.getByRole("group", { name: "Dispute about K1" })).toContainText("The rate limiter in auth.rs allows ten.");
  await shot("knowledge-disputed");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

  // K2 holds: K1 is kept, marked replaced.
  await k1.getByRole("group", { name: "Dispute about K1" }).getByRole("button", { name: "K2 holds" }).click();
  await expect(k.getByRole("status").filter({ hasText: "Settled: K2 holds. K1 is replaced" })).toBeVisible();
  await expect(k.getByText("Nothing disputed")).toBeVisible();
  await k.getByRole("tab", { name: "All" }).click();
  await expect(k.getByRole("listitem", { name: /^K1 / })).toContainText(/Replaced since/);

  // The topic filters the list.
  await chooseIn(k, k.getByLabel("Topic"), "login");
  await expect(k.getByRole("listitem", { name: /^K\d/ })).toHaveCount(2);

  // A person disputes an entry in their own words.
  // Its actions are named on the card, not only on hover (a phone has none).
  await expect(k.getByRole("listitem", { name: /^K2 / }).getByRole("button", { name: "Dispute K2" })).toHaveText("Dispute");
  await k.getByRole("listitem", { name: /^K2 / }).getByRole("button", { name: "Dispute K2" }).click();
  const dialog = k.getByRole("dialog", { name: "Dispute K2" });
  await dialog.getByLabel("Why it is wrong").fill("We raised it to twenty last week.");
  await dialog.getByRole("button", { name: "Dispute" }).click();
  await expect(dialog).toBeHidden();
  await expect(k.getByRole("listitem", { name: /^K2 / }).getByText("Disputed", { exact: true })).toBeVisible();

  // A confidential entry doesn't reach a model in the cloud.
  await kApi(api, project.id, "POST", "", { title: "Margins are forty percent", body: "Per the finance team.", category: "Requirement", label: "confidential", sources: [] });
  expect((await asAgent("knowledge_get", { numbers: [3] })).is_error).toBe(true);
  // A number typed into the address is searched as text.
  k = await openKnowledge(page, project.id, "show=all&q=3");
  await expect(k.getByRole("listitem", { name: /^K3 / })).toBeVisible();
  // The filters are in the address: without them, every entry.
  k = await openKnowledge(page, project.id, "show=all");
  await expect(k.getByRole("listitem", { name: /^K3 / }).getByText("Confidential")).toBeVisible();

  // A task that learned nothing and read nothing has no Knowledge in its details.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
  await expect(page.locator("label", { hasText: "LABELS" }).locator("visible=true")).toBeVisible();
  await expect(page.getByRole("region", { name: "Knowledge" })).toHaveCount(0);
});

test("a Confluence site's pages are checked by their version, signed in with the project's account", async ({ page, project, api }) => {
  // A Confluence that answers as "Me" with the right token; page 42 changes when the test says.
  let version = 1;
  let text = "<p>Five logins a minute.</p>";

  const server = createServer((req, res) => {
    const signed = req.headers.authorization === `Basic ${Buffer.from("me@acme.test:right").toString("base64")}`;
    res.setHeader("content-type", "application/json");

    if (req.url === "/rest/api/user/current") return res.end(JSON.stringify(signed ? { displayName: "Me" } : { type: "anonymous" }));

    if (!signed) {
      res.statusCode = 401;

      return res.end("{}");
    }

    if (req.url?.startsWith("/rest/api/content/42")) return res.end(JSON.stringify({ title: "Login limits", version: { number: version }, body: { storage: { value: text } } }));
    res.statusCode = 404;
    res.end("{}");
  });

  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  // SAFETY: a server listening on a TCP port has an AddressInfo address.
  const site = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;

  try {
    await page.goto(`/p/${project.id}/settings#connections`);
    const section = page.getByRole("region", { name: "Confluence", exact: true });
    // Jira Data Center's plugin reads its Confluence too, in a section of its own.
    await expect(page.getByRole("region", { name: "Confluence Data Center" })).toBeVisible();
    await section.getByRole("button", { name: "Add a site" }).click();
    const form = section.getByRole("form", { name: "Add a Confluence site" });
    await form.getByLabel("Site").fill(site);
    await form.getByLabel("Account").fill("me@acme.test");
    await form.getByLabel("Token").fill("wrong");
    await form.getByRole("button", { name: "Sign in and save" }).click();
    await expect(form).toContainText("didn't sign in");
    await form.getByLabel("Token").fill("right");
    await form.getByRole("button", { name: "Sign in and save" }).click();
    await expect(section.getByRole("list", { name: "Confluence sites" })).toContainText(site);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

    await kApi(api, project.id, "POST", "", {
      title: "Five logins a minute",
      body: "Per address.",
      category: "Requirement",
      sources: [{ kind: "url", reference: "Login limits", url: `${site}/spaces/ENG/pages/42/Login+limits` }],
    });
    const k = await openKnowledge(page, project.id);
    const entry = k.getByRole("listitem", { name: /^K1 / });
    await entry.getByRole("button", { name: "Check K1's sources now" }).click();
    await expect(entry.getByRole("list", { name: "Sources" }).getByText("Unchanged")).toBeAttached();

    version = 2;
    text = "<p>Ten logins a minute.</p>";
    await entry.getByRole("button", { name: "Check K1's sources now" }).click();
    await expect(entry.getByText("Out of date", { exact: true })).toBeVisible();
  } finally {
    server.close();
  }
});

test("an owner finds an MCP server's read-only tools and ticks them to be called again", async ({ page, project, api, shot }) => {
  // A stdio MCP server in a few lines of shell: one read-only tool, one that writes.
  const server = String.raw`while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"serverInfo\":{\"name\":\"t\",\"version\":\"1\"}}}" ;;
    *'"method":"tools/list"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"get_page\",\"annotations\":{\"readOnlyHint\":true}},{\"name\":\"delete_page\"}]}}" ;;
  esac
done`;

  writeFileSync(join(project.path, ".mcp.json"), JSON.stringify({ mcpServers: { wiki: { command: "sh", args: ["-c", server] } } }));
  await page.goto(`/p/${project.id}/settings`);
  const k = knowledge(page);
  const tools = k.getByRole("group", { name: "MCP tools called again" });
  await expect(tools.getByText("No source came from an MCP tool yet.")).toBeVisible();
  await tools.getByRole("button", { name: "Find read-only tools" }).click();

  // The read-only one is ticked as a suggestion; the other isn't. Nothing is kept before Save.
  await expect(tools.getByRole("checkbox", { name: /wiki › get_page/ })).toBeChecked();
  await expect(tools.getByRole("checkbox", { name: /wiki › delete_page/ })).not.toBeChecked();
  await shot("knowledge-mcp-tools");
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  await k.getByRole("form", { name: "Knowledge" }).getByRole("button", { name: "Save" }).click();
  await expect(k.getByRole("form", { name: "Knowledge" }).getByRole("status")).toHaveText("Saved.");
  const saved = await kApi<{ settings: { mcp_safe: string[] } }>(api, project.id, "GET", "?state=proposed");
  expect(saved.settings.mcp_safe).toEqual(["wiki/get_page"]);

  // Ticked, it is listed again after a reload, before the servers are asked.
  await page.reload();
  await expect(tools.getByRole("checkbox", { name: /wiki › get_page/ })).toBeChecked();
});
