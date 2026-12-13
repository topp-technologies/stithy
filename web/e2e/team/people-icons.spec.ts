import { e2eEnv } from "../env";
import { expect, isPhone, test } from "../fixtures";
import { runnerFor, type Runner } from "../runner";

// With several people: who did something on a task, and who started an
// agent, by their picture, named on hover.

type Task = { id: string };

type Session = { id: string; state: string };

/** The runners of the people the tests made, stopped after each. */
const runners: Runner[] = [];

test.afterEach(() => {
  for (const r of runners.splice(0)) r.stop();
});

let added = 0;

const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");

test("people show by their picture in the timeline and the agents list", async ({ page, browser, project, api, shot }) => {
  // Its own name: other specs make people in the same worker, counting from 1 too.
  const username = `ingrid-pic-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "ingrids-password-1";
  const ingrid = await api.call<{ id: string }>("POST", "/users", { username, password, display_name: "Ingrid Berg", is_admin: true });
  await api.call("PUT", `/projects/${project.id}/members/${ingrid.id}`, { role: "member" });
  const task = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Fix the login" });

  // Ingrid adds a picture, a note and an agent (on her runner).
  const context = await browser.newContext({ baseURL: e2eEnv("URL") });
  const login = await context.request.post("/api/auth/login", { data: { username, password } });
  runners.push(await runnerFor(username, context.request));
  // SAFETY: the login's answer, a SessionInfo.
  const csrf = ((await login.json()) as { csrf_token: string }).csrf_token;
  const headers = { "x-csrf-token": csrf };
  expect((await context.request.put("/api/auth/me/avatar", { headers: { ...headers, "content-type": "image/png" }, data: png })).ok()).toBe(true);
  expect((await context.request.post(`/api/tasks/${task.id}/notes`, { headers, data: { text: "Seen it on Safari too" } })).ok()).toBe(true);
  const started = await context.request.post(`/api/tasks/${task.id}/sessions`, { headers, data: { harness: "claude" } });
  expect(started.ok()).toBe(true);
  // SAFETY: the answer to starting a session, the session.
  const session = (await started.json()) as Session;
  await context.close();

  // In the timeline: her picture, her name on hover.
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const timeline = page.getByRole("navigation", { name: "Timeline" });
  const note = timeline.getByRole("button", { name: /Seen it on Safari too/ });
  const icon = note.getByRole("img", { name: `Ingrid Berg · ${username}` });
  await expect(icon).toBeVisible();
  await expect(icon).toHaveAttribute("title", `Ingrid Berg · ${username}`);
  await expect(note).not.toContainText(username);
  await expect.poll(() => icon.locator("img").evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1);
  // The agent she started says so.
  await expect(timeline.getByRole("img", { name: `Started by Ingrid Berg · ${username}` }).first()).toBeVisible();
  await shot("team-timeline-people");

  // And so does the Agents list.
  await page.goto(`/p/${project.id}/sessions`);
  await expect(page.getByRole("link", { name: new RegExp(`#\\d+`) }).getByRole("img", { name: `Started by Ingrid Berg · ${username}` }).first()).toBeVisible();
  await api.call("POST", `/sessions/${session.id}/stop`);
});
