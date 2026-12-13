import { createServer } from "node:http";

import { choose, expect, test } from "../fixtures";
import { serverPort } from "../net";
import type { JsonValue } from "../../src/parse";

// Assignees from a tracker: a person the sync can't match is set by hand in
// the source's People, and the tasks that follow the tracker follow at once.

type Task = { id: string; title: string; assignee_id: string | null };

/** A GitHub with one issue assigned to `dana-gh`, who matches nobody here. */
async function fakeGitHub() {
  const issue = {
    number: 1,
    title: "Export as CSV",
    body: "",
    labels: [],
    state: "open",
    html_url: "https://github.com/acme/app/issues/1",
    assignee: { login: "dana-gh" },
    updated_at: "2024-05-01T10:00:00Z",
    comments: 0,
  };

  const server = createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://x");

    const send = (value: JsonValue) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };

    if (url.pathname === "/repos/acme/app/issues") return send(url.searchParams.get("page") === "1" ? [issue] : []);

    if (url.pathname === "/repos/acme/app/issues/1") return send(issue);
    res.writeHead(404).end("{}");
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  return { url: `http://127.0.0.1:${serverPort(server)}`, close: () => server.close() };
}

let added = 0;

test("a tracker's assignee is set to a member by hand, and the task follows", async ({ page, project, api, shot }) => {
  // Its own name: other specs make a dana in the same worker, counting from 1 too.
  const username = `dana-imp-${process.pid}-${++added}-${test.info().project.name}`;
  const dana = await api.call<{ id: string }>("POST", "/users", { username, password: "danas-password-1", display_name: "Dana" });
  await api.call("PUT", `/projects/${project.id}/members/${dana.id}`, { role: "member" });
  const github = await fakeGitHub();

  try {
    const source = await api.call<{ id: string; name: string }>("POST", `/projects/${project.id}/imports`, {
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

    await api.call("POST", `/imports/${source.id}/sync`);
    const board = await api.call<{ tasks: Task[] }>("GET", `/projects/${project.id}/board`);
    const task = board.tasks.find((t) => t.title === "Export as CSV")!;
    expect(task.assignee_id).toBeNull();

    await page.goto(`/p/${project.id}/settings#connections`);
    await page.getByRole("article", { name: "GitHub" }).getByRole("button", { name: "Edit" }).click();
    const people = page.getByRole("dialog").getByRole("region", { name: "People" });
    const row = people.getByRole("listitem", { name: "dana-gh" });
    await expect(row).toContainText("not matched");
    await choose(row.getByRole("combobox", { name: "Who dana-gh is" }), /^Dana/);
    await expect(row).toContainText("set by hand");
    await shot("team-import-people");

    await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${task.id}`)).assignee_id).toBe(dana.id);
    // And it stays so on the next sync.
    await api.call("POST", `/imports/${source.id}/sync`);
    expect((await api.call<Task>("GET", `/tasks/${task.id}`)).assignee_id).toBe(dana.id);
  } finally {
    github.close();
  }
});
