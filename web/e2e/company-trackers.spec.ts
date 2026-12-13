import { createServer, type IncomingMessage } from "node:http";

import { expect, serverPort, test } from "./fixtures";
import type { JsonValue } from "../src/parse";

type Workflow = { initial: string; nodes: JsonValue[]; edges: JsonValue[] };

/** A Jira Data Center: no Cloud search (404), its issues through `/rest/api/2/search`, a personal access token. */
async function fakeJiraDataCenter() {
  const seen = { bearer: new Array<string>() };

  const issue = (n: number, summary: string) => ({
    id: String(10000 + n),
    key: `ENG-${n}`,
    fields: {
      summary,
      description: "h2. Steps\nOpen the report for March.",
      status: { name: "Open", statusCategory: { key: "new" } },
      labels: ["backend"],
      issuetype: { name: "Story" },
      updated: "2026-12-01T12:00:00.000+0100",
    },
  });

  const server = createServer((req, res) => {
    const path = (req.url ?? "").split("?")[0]!;
    seen.bearer.push(req.headers.authorization ?? "");

    const json = (value: JsonValue, status = 200) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    if (path === "/rest/api/2/search/jql") return json({ errorMessages: ["Not found"] }, 404);

    if (path === "/rest/api/2/myself") return json({ name: "ann", displayName: "Ann Smith" });

    if (path === "/rest/api/2/search") return json({ issues: [issue(7, "Monthly report misses March")], total: 1, startAt: 0 });
    json({}, 404);
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { seen, url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

/** A Bitbucket Data Center repository PRJ/app that keeps the pull requests Stithy opens. */
async function fakeBitbucket() {
  const opened = new Array<{ title: string; fromRef: { id: string }; toRef: { id: string } }>();
  const api = "/rest/api/1.0/projects/PRJ/repos/app";

  const pr = () => ({
    id: 7,
    title: opened[0]?.title ?? "",
    state: "OPEN",
    draft: false,
    links: { self: [{ href: "https://bitbucket.acme.test/projects/PRJ/repos/app/pull-requests/7/overview" }] },
    fromRef: { latestCommit: "abc123" },
  });

  const body = async (req: IncomingMessage) => {
    let text = "";

    for await (const chunk of req) text += chunk;

    return JSON.parse(text || "{}");
  };

  const server = createServer(async (req, res) => {
    const path = (req.url ?? "").split("?")[0]!;

    const json = (value: JsonValue, status = 200) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    if (path === api) return json({ slug: "app", project: { key: "PRJ" } });

    if (path === "/plugins/servlet/applinks/whoami") {
      res.writeHead(200, { "content-type": "text/plain" });

      return res.end("ann");
    }

    if (path === `${api}/pull-requests` && req.method === "POST") {
      opened.push(await body(req));

      return json(pr(), 201);
    }

    if (path === `${api}/pull-requests`) return json({ values: opened.length ? [pr()] : [], isLastPage: true });

    if (path === `${api}/pull-requests/7`) return json(pr());

    if (path === `${api}/pull-requests/7/activities`) return json({ values: [], isLastPage: true });

    if (path.startsWith("/rest/build-status/1.0/commits/")) return json({ values: [], isLastPage: true });
    json({}, 404);
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { opened, url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

test("Jira Data Center brings its issues as tasks; Bitbucket Data Center gets the task's pull request", async ({ page, project, api, shot }) => {
  const jira = await fakeJiraDataCenter();
  const bitbucket = await fakeBitbucket();

  try {
    await page.goto(`/p/${project.id}/settings#connections`);

    const add = async (tracker: RegExp, fields: [string, string][]) => {
      await page.getByRole("button", { name: "Add a connection" }).first().click();
      const dialog = page.getByRole("dialog", { name: "Add a connection" });
      await dialog.getByRole("radio", { name: tracker }).click();

      for (const [label, value] of fields) await dialog.getByLabel(label, { exact: true }).fill(value);
      await dialog.getByRole("button", { name: "Connect", exact: true }).click();
      await expect(dialog).toBeHidden();
    };

    // Jira Data Center with a personal access token: its issue is a task at once.
    await add(/^Jira Data Center/, [
      ["Jira address", jira.url],
      ["JQL", "project = ENG AND statusCategory != Done"],
      ["Token", "pat"],
    ]);
    await expect.poll(async () => (await api.call<{ tasks: { title: string }[] }>("GET", `/projects/${project.id}/board`)).tasks.map((t) => t.title), { timeout: 10_000 }).toContain("Monthly report misses March");
    expect(jira.seen.bearer).toContain("Bearer pat");
    const card = page.getByRole("article", { name: /Jira/ });
    // Synced by hand while its first sync may still run: that one's outcome, not "syncing already".
    await card.getByRole("button", { name: "Sync now" }).click();
    await expect(card.getByRole("status")).toContainText(/^Synced: /);
    await expect(card).not.toContainText("syncing already");

    // Bitbucket Data Center: it has no issues, its pull requests are linked.
    await add(/^Bitbucket/, [
      ["Bitbucket address", bitbucket.url],
      ["Repository", "PRJ/app"],
      ["Token", "tok"],
    ]);
    await shot("company-trackers");

    // A button of the workflow sets up the task's worktree and opens its pull request on Bitbucket.
    const workflow = await api.compose<Workflow>("plan");
    workflow.nodes.push(
      { id: "pr-button", state: workflow.initial, label: "Open the pull request", x: 0, y: 600, type: "button", agent: false },
      { id: "pr-worktree", state: workflow.initial, x: 260, y: 600, type: "ensure_worktree" },
      { id: "pr-open", state: workflow.initial, x: 520, y: 600, type: "open_pull_request" },
    );
    workflow.edges.push({ from: "pr-button", to: "pr-worktree" }, { from: "pr-worktree", to: "pr-open" });
    await api.call("PUT", `/projects/${project.id}/workflow`, workflow);
    const task = await api.call<{ id: string; number: number }>("POST", `/projects/${project.id}/tasks`, { title: "Add March to the report" });

    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    await page.getByRole("button", { name: "Open the pull request" }).first().click();
    await page.getByRole("dialog", { name: "Open the pull request" }).getByRole("button", { name: "Open the pull request" }).click();
    await expect.poll(() => bitbucket.opened.length, { timeout: 15_000 }).toBe(1);
    expect(bitbucket.opened[0]).toMatchObject({ title: "Add March to the report", toRef: { id: "refs/heads/main" } });
    expect(bitbucket.opened[0]!.fromRef.id).toMatch(new RegExp(`^refs/heads/task-${task.number}-`));
    await expect(page.getByRole("link", { name: /PRJ\/app#7/ }).first()).toBeVisible();
    await shot("company-trackers-pull-request");
  } finally {
    jira.close();
    bitbucket.close();
  }
});
