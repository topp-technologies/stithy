import { e2eEnv } from "../env";
import { choose, expect, test } from "../fixtures";

// Several users: an admin adds one and makes them a member of a
// project; they sign in and see it.

let added = 0;

test("an admin adds a user, who joins a project and sees it", async ({ page, browser, project, shot }) => {
  const username = `bob-${process.pid}-${++added}-${test.info().project.name}`;
  const password = "bobs-password-1";

  await page.goto("/settings/users");
  await page.getByRole("button", { name: "Add user" }).first().click();
  const dialog = page.getByRole("dialog", { name: "Add user" });
  await dialog.getByLabel("Username").fill(username);
  await dialog.getByLabel("Initial password").fill(password);
  await dialog.getByRole("button", { name: "Add user" }).click();
  await expect(page.getByText(username).first()).toBeVisible();
  await shot("team-users");

  await page.goto(`/p/${project.id}/settings#members`);
  await choose(page.getByLabel("Add a member"), new RegExp(username));
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect(page.getByRole("button", { name: `Remove ${username}` })).toBeVisible();

  const context = await browser.newContext({ baseURL: e2eEnv("URL"), viewport: page.viewportSize() });
  const login = await context.request.post("/api/auth/login", { data: { username, password } });
  expect(login.ok()).toBe(true);
  const own = await context.newPage();
  await own.goto("/projects");
  await expect(own.getByText(project.name).locator("visible=true").first()).toBeVisible();
  // The tutorial adds a project of its own, as only admins may: a member isn't offered it.
  await expect(own.getByRole("button", { name: /tutorial/i })).toHaveCount(0);
  // SAFETY: the login's answer, a SessionInfo.
  const csrf = ((await login.json()) as { csrf_token: string }).csrf_token;
  expect((await context.request.post("/api/tutorial", { headers: { "x-csrf-token": csrf } })).status()).toBe(403);
  await context.close();

  // A new password: said so once set.
  await page.goto("/settings/users");
  await page.getByRole("button", { name: `Actions for ${username}` }).click();
  await page.getByRole("menuitem", { name: "Reset password" }).click();
  const reset = page.getByRole("dialog", { name: new RegExp(`Reset password for .*${username}|Reset password for`) });
  await reset.getByLabel("New password").fill("bobs-password-2");
  await reset.getByRole("button", { name: "Set password" }).click();
  await expect(reset).toBeHidden();
  await expect(page.getByRole("status").filter({ hasText: "password is set" })).toContainText("open sessions are logged out");

  // Disabling asks in the page first.
  await page.goto("/settings/users");
  await page.getByRole("button", { name: `Actions for ${username}` }).click();
  await page.getByRole("menuitem", { name: "Disable" }).click();
  const ask = page.getByRole("dialog", { name: `Disable ${username}?` });
  await expect(ask).toContainText("They are logged out");
  await ask.getByRole("button", { name: "Disable" }).click();
  await expect(ask).toBeHidden();
  expect((await browser.newContext({ baseURL: e2eEnv("URL") }).then((c) => c.request.post("/api/auth/login", { data: { username, password: "bobs-password-2" } }))).ok()).toBe(false);
});
