import { createHmac } from "node:crypto";
import { createServer } from "node:http";

import type { Page } from "@playwright/test";

import { expect, isPhone, test, serverPort } from "./fixtures";
import type { JsonValue } from "../src/parse";

/** Phones keep the links in the Details tab. */
const showLinks = async (page: Page) => {
  if (isPhone(page)) await page.getByRole("tab", { name: "Details" }).click();
};

/** A GitHub with one issue the test closes and reopens; the list answers by state. */
async function fakeGitHub() {
  const issue = { open: true };

  const json = (n: number) => ({
    number: n,
    title: "Crash on start",
    body: "It crashes.",
    labels: [{ name: "bug" }],
    state: issue.open ? "open" : "closed",
    html_url: `https://github.com/acme/app/issues/${n}`,
  });

  const server = createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://x");

    const send = (value: JsonValue) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    if (url.pathname === "/repos/acme/app/issues") {
      const wantOpen = (url.searchParams.get("state") ?? "open") === "open";

      return send(url.searchParams.get("page") === "1" && wantOpen === issue.open ? [json(1)] : []);
    }

    if (url.pathname === "/repos/acme/app/issues/1" && req.method === "PATCH") {
      let body = "";
      req.on("data", (chunk: Buffer) => (body += chunk.toString()));
      req.on("end", () => {
        // SAFETY: Stithy's own request, as the GitHub client sends it.
        issue.open = (JSON.parse(body) as { state: string }).state === "open";
        send(json(1));
      });

      return;
    }

    if (url.pathname === "/repos/acme/app/issues/1") return send(json(1));
    res.writeHead(404).end("{}");
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { issue, url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

test("an imported issue closed upstream: the next sync and the task's sync button follow it", async ({ page, project, api, shot }) => {
  const github = await fakeGitHub();

  try {
    const source = await api.call<{ id: string }>("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "GitHub",
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

    // A failed sync keeps the last good summary next to its error: the error first.
    type Synced = { last_result: string | null; last_error: string | null };

    const first = await api.call<Synced>("POST", `/imports/${source.id}/sync`);
    expect(first.last_error).toBeNull();
    expect(first.last_result).toBe("1 new");
    const board = await api.call<{ tasks: { id: string; title: string }[] }>("GET", `/projects/${project.id}/board`);
    const task = board.tasks.find((t) => t.title === "Crash on start")!;

    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    await showLinks(page);
    const ticket = page.getByRole("link", { name: /#1\b/ }).first();
    await expect(ticket).toContainText("open");

    // Closed upstream: it leaves the "open" list, and the source's sync still sees it.
    github.issue.open = false;
    const synced = await api.call<Synced>("POST", `/imports/${source.id}/sync`);
    expect(synced.last_error).toBeNull();
    expect(synced.last_result).toBe("1 updated");
    // (The page may not be listening yet this soon after loading.)
    await page.reload();
    await showLinks(page);
    await expect(ticket).toContainText("closed");

    // Reopened: the task's own sync button brings it back right away.
    github.issue.open = true;
    await page.getByRole("button", { name: "Sync #1 now" }).first().click();
    await expect(ticket).toContainText("open");
    await shot("issue-sync");
  } finally {
    github.close();
  }
});

/** A GitHub with one issue whose title, comments and change time the test sets. */
async function talkativeGitHub() {
  const issue = {
    title: "Login fails",
    updated: "2024-05-01T10:00:00Z",
    comments: new Array<{ id: number; user: { login: string }; body: string; html_url: string; created_at: string }>(),
  };

  const comment = (id: number, login: string, body: string, at: string) => ({
    id,
    user: { login },
    body,
    html_url: `https://github.com/acme/app/issues/1#issuecomment-${id}`,
    created_at: at,
  });

  const json = () => ({
    number: 1,
    title: issue.title,
    body: "Steps in the log.",
    labels: [],
    state: "open",
    html_url: "https://github.com/acme/app/issues/1",
    updated_at: issue.updated,
    comments: issue.comments.length,
  });

  const server = createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://x");

    const send = (value: JsonValue) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    if (url.pathname === "/repos/acme/app/issues") return send(url.searchParams.get("page") === "1" ? [json()] : []);

    if (url.pathname === "/repos/acme/app/issues/1") return send(json());

    if (url.pathname === "/repos/acme/app/issues/1/comments") return send(url.searchParams.get("page") === "1" ? issue.comments : []);
    res.writeHead(404).end("{}");
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { issue, comment, url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

test("a signed webhook delivery syncs the connection at once; one without the secret is refused", async ({ page, project, api, baseURL, shot }) => {
  const github = await fakeGitHub();

  try {
    const source = await api.call<{ id: string }>("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "acme/app",
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

    await page.goto(`/p/${project.id}/settings#connections`);
    const card = page.getByRole("article", { name: "acme/app" });
    await expect(card).toContainText("Never synced");
    await card.getByRole("button", { name: "Edit" }).click();
    const dialog = page.getByRole("dialog", { name: "Edit acme/app" });
    const hook = dialog.getByRole("group", { name: "Changes at once" });
    await expect(hook).toContainText("the repository's Settings → Webhooks");
    await expect(hook).toContainText(`/api/hooks/connections/${source.id}`);
    await hook.getByRole("button", { name: "Show the secret" }).click();
    const { secret } = await api.call<{ secret: string }>("GET", `/imports/${source.id}/webhook`);
    await expect(hook).toContainText(secret);
    await shot("connection-webhook");
    await dialog.getByRole("button", { name: "Cancel" }).click();

    const body = JSON.stringify({ action: "submitted", review: { state: "approved" }, pull_request: { number: 212 } });

    const deliver = (key: string) =>
      fetch(`${baseURL}/api/hooks/connections/${source.id}`, {
        method: "POST",
        headers: { "content-type": "application/json", "x-github-event": "pull_request_review", "x-hub-signature-256": `sha256=${createHmac("sha256", key).update(body).digest("hex")}` },
        body,
      });

    expect((await deliver("guessed")).status).toBe(403);
    expect((await deliver(secret)).status).toBe(202);
    await expect(card).toContainText("Webhook: last delivery");
    await expect(card).toContainText("pull_request_review (approved) on #212");
    // The sync it asked for ran: the issue is a task.
    await expect(card).toContainText("1 new");
  } finally {
    github.close();
  }
});

test("the tracker's comments show on the timeline; an upstream edit of a field edited here waits for a choice", async ({
  page,
  project,
  api,
  shot,
}) => {
  const github = await talkativeGitHub();
  github.issue.comments.push(github.comment(1, "ann", "Happens on Firefox only.", "2024-05-01T10:00:00Z"));

  try {
    const source = await api.call<{ id: string }>("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "GitHub",
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

    const first = await api.call<{ last_result: string | null; last_error: string | null }>("POST", `/imports/${source.id}/sync`);
    expect(first.last_error).toBeNull();
    expect(first.last_result).toBe("1 new, 1 comment");
    const board = await api.call<{ tasks: { id: string; title: string }[] }>("GET", `/projects/${project.id}/board`);
    const task = board.tasks.find((t) => t.title === "Login fails")!;

    // Renamed here, then renamed and commented on upstream.
    await api.call("PATCH", `/tasks/${task.id}`, { title: "Login fails on Firefox" });
    github.issue.title = "Login broken";
    github.issue.updated = "2024-05-02T10:00:00Z";
    github.issue.comments.push(github.comment(2, "bob", "Also on Safari.", "2024-05-02T10:00:00Z"));
    const second = await api.call<{ last_result: string | null; last_error: string | null }>("POST", `/imports/${source.id}/sync`);
    // (The ticket badge takes the new title.)
    expect(second.last_error).toBeNull();
    expect(second.last_result).toBe("1 updated, 1 comment");

    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    const held = page.getByRole("region", { name: "Changed upstream" });
    await expect(held).toContainText("“Login broken”");
    await shot("upstream-held");

    if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
    const story = page.getByRole("navigation", { name: "Timeline" });
    await expect(story.getByRole("button", { name: /Happens on Firefox only\./ })).toBeVisible();
    await expect(story.getByRole("button", { name: /Also on Safari\./ })).toContainText("bob on the issue");
    await expect(story.getByRole("button", { name: /title changed upstream to “?"?Login broken/ })).toBeVisible();
    await story.getByRole("button", { name: /Also on Safari\./ }).click();
    await expect(page.getByRole("link", { name: "Open on the tracker" })).toHaveAttribute("href", /issuecomment-2$/);

    // Take theirs: the title follows the tracker again.
    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    await held.getByRole("button", { name: "Take theirs" }).click();
    await expect(held).toHaveCount(0);
    expect((await api.call<{ title: string }>("GET", `/tasks/${task.id}`)).title).toBe("Login broken");
  } finally {
    github.close();
  }
});

test("a source renames the tracker's labels, and a node closes the issue when the task is done", async ({ page, project, api, shot }) => {
  const github = await fakeGitHub();

  try {
    const source = await api.call<{ id: string }>("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "GitHub",
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

    // The rename, set in the source's form.
    await page.goto(`/p/${project.id}/settings#connections`);
    await page.getByRole("button", { name: "Edit" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Edit GitHub" });
    await dialog.getByRole("button", { name: "Add rename" }).click();
    await dialog.getByLabel("Tracker's name").fill("bug");
    await dialog.getByLabel("Label here").fill("type::bug");
    await shot("label-rename");
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(dialog).toBeHidden();

    await api.call("POST", `/imports/${source.id}/sync`);

    type Board = { tasks: { id: string; title: string; labels: string[] }[] };

    const task = (await api.call<Board>("GET", `/projects/${project.id}/board`)).tasks.find((t) => t.title === "Crash on start")!;
    expect(task.labels).toEqual(["type::bug"]);

    // Done here closes it there.
    const wf = await api.compose<{ name: string; nodes: JsonValue[]; edges: JsonValue[] }>();
    wf.nodes = [
      { id: "done", state: "done", x: 0, y: 0, type: "entered", from: [] },
      { id: "close", state: "done", x: 200, y: 0, type: "set_ticket_status", status: "closed" },
    ];
    wf.edges = [{ from: "done", to: "close" }];
    await api.call("PUT", `/projects/${project.id}/workflow`, wf);
    await api.call("POST", `/tasks/${task.id}/move`, { state: "done" });
    await expect.poll(() => github.issue.open).toBe(false);

    await page.goto(`/p/${project.id}/tasks/${task.id}`);
    await showLinks(page);
    await expect(page.getByRole("link", { name: /#1\b/ }).first()).toContainText("closed");

    if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
    await expect(page.getByRole("navigation", { name: "Timeline" })).toContainText("Set acme/app#1 to “closed” on GitHub");
  } finally {
    github.close();
  }
});

test("a sync that finds nothing keeps the last change in sight, and a second source of the same tracker imports nothing twice", async ({ page, project, api }) => {
  const github = await fakeGitHub();

  const source = (name: string) =>
    api.call<{ id: string }>("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name,
      base_url: github.url,
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

  try {
    type Synced = { last_result: string | null; last_error: string | null; last_change: string | null };

    const first = await source("GitHub");
    expect((await api.call<Synced>("POST", `/imports/${first.id}/sync`)).last_result).toBe("1 new");
    const again = await api.call<Synced>("POST", `/imports/${first.id}/sync`);
    expect([again.last_result, again.last_change]).toEqual(["Up to date", "1 new"]);

    // The same issues through a second source: still one task.
    const twin = await source("GitHub again");
    expect((await api.call<Synced>("POST", `/imports/${twin.id}/sync`)).last_error).toBeNull();
    const board = await api.call<{ tasks: { title: string }[] }>("GET", `/projects/${project.id}/board`);
    expect(board.tasks.filter((t) => t.title === "Crash on start")).toHaveLength(1);

    await page.goto(`/p/${project.id}/settings#connections`);
    await expect(page.getByText(/Up to date · 1 new (just now|\dm ago)/).first()).toBeVisible();
    // The link led to its section, and the side menu says so.
    await expect(page.getByRole("heading", { name: "CONNECTIONS" })).toBeInViewport();

    if (!isPhone(page)) await expect(page.getByRole("navigation", { name: "Project settings sections" }).getByRole("link", { name: "Connections" })).toHaveAttribute("aria-current", "location");
  } finally {
    github.close();
  }
});

test("a source added in the settings brings its issues at once, without Sync now", async ({ page, project, api }) => {
  const github = await fakeGitHub();

  try {
    await page.goto(`/p/${project.id}/settings#connections`);
    await page.getByRole("button", { name: "Add a connection" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Add a connection" });
    await dialog.getByRole("radio", { name: "GitHub" }).click();
    await dialog.getByLabel("API address").fill(github.url);
    await dialog.getByLabel("Repository").fill("acme/app");
    await dialog.getByLabel("Token").fill("tok");
    await dialog.getByRole("button", { name: "Connect", exact: true }).click();

    // Not at the next poll: the issue is a task before half a minute is over.
    await expect
      .poll(async () => (await api.call<{ tasks: { title: string }[] }>("GET", `/projects/${project.id}/board`)).tasks.map((t) => t.title), { timeout: 5_000 })
      .toContain("Crash on start");
    await expect(page.getByRole("article", { name: "GitHub" })).not.toContainText("Never synced");
    // Synced again by hand, it says what it found (nothing new by now).
    await page.getByRole("article", { name: "GitHub" }).getByRole("button", { name: "Sync now" }).click();
    await expect(page.getByRole("article", { name: "GitHub" }).getByRole("status")).toContainText(/^Synced: /);

    // The palette finds it by the tracker's key too.
    await page.goto(`/p/${project.id}/board`);
    await expect(page.getByRole("link", { name: "Project settings" })).toBeVisible();
    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("combobox").fill("acme/app#1");
    await expect(palette.getByRole("option", { name: /Crash on start/ })).toBeVisible();
  } finally {
    github.close();
  }
});
