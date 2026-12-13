import { e2eEnv } from "../env";
import { expect, test } from "../fixtures";
import { runnerFor, type Runner } from "../runner";

// Someone else's agent: its page says whose it is before its prompt opens,
// once; then what you type goes to it.

type Task = { id: string };

type Session = { id: string; state: string };

/** The runners of the people the tests made, stopped after each. */
const runners: Runner[] = [];

test.afterEach(() => {
  for (const r of runners.splice(0)) r.stop();
});

let added = 0;

test("typing into someone else's agent starts with saying whose it is", async ({ page, browser, project, api, shot }) => {
  const username = `ole-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "oles-password-1";
  const ole = await api.call<{ id: string }>("POST", "/users", { username, password, display_name: "Ole Hansen", is_admin: true });
  await api.call("PUT", `/projects/${project.id}/members/${ole.id}`, { role: "member" });
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Tidy the README" });

  // Ole starts an agent on the task, on his runner.
  const context = await browser.newContext({ baseURL: e2eEnv("URL") });
  const login = await context.request.post("/api/auth/login", { data: { username, password } });
  runners.push(await runnerFor(username, context.request));
  // SAFETY: the login's answer, a SessionInfo.
  const csrf = ((await login.json()) as { csrf_token: string }).csrf_token;
  const started = await context.request.post(`/api/tasks/${task.id}/sessions`, { headers: { "x-csrf-token": csrf }, data: { harness: "claude" } });
  expect(started.ok()).toBe(true);
  // SAFETY: the answer to starting a session, the session.
  const session = (await started.json()) as Session;
  await context.close();

  await page.goto(`/p/${project.id}/sessions/${session.id}`);
  const theirs = page.getByRole("group", { name: "Someone else's agent" });
  await expect(theirs).toContainText("Ole Hansen's agent.");
  await expect(theirs).toContainText("it acts as Ole Hansen");
  await expect(page.getByRole("button", { name: "Send prompt" })).toHaveCount(0);
  await shot("team-their-agent");

  // Once said, the prompt is there, and stays after a reload.
  await theirs.getByRole("button", { name: "Type into it" }).click();
  await expect(theirs).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Send prompt" }).first()).toBeVisible();
  await page.reload();
  await expect(page.getByRole("button", { name: "Send prompt" }).first()).toBeVisible();
  await expect(page.getByRole("group", { name: "Someone else's agent" })).toHaveCount(0);

  // A member too: it says whose it is first.
  const member = `mia-${process.pid}-${added}-${test.info().project.name}`;
  const mia = await api.call<{ id: string }>("POST", "/users", { username: member, password: "mias-password-1" });
  await api.call("PUT", `/projects/${project.id}/members/${mia.id}`, { role: "member" });
  const other = await browser.newContext({ baseURL: e2eEnv("URL") });
  expect((await other.request.post("/api/auth/login", { data: { username: member, password: "mias-password-1" } })).ok()).toBe(true);
  const miasPage = await other.newPage();
  await miasPage.goto(`/p/${project.id}/sessions/${session.id}`);
  await expect(miasPage.getByRole("group", { name: "Someone else's agent" })).toContainText("Ole Hansen's agent.");
  await expect(miasPage.getByRole("button", { name: "Type into it" })).toBeVisible();
  await other.close();
  await api.call("POST", `/sessions/${session.id}/stop`);
});
