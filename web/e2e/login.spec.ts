import { ADMIN } from "./env";
import { expect, test } from "./fixtures";

test.use({ storageState: { cookies: [], origins: [] } });

test("login rejects a wrong password, then signs in", async ({ page, shot }) => {
  await page.goto("/projects");
  await expect(page).toHaveURL(/\/login/);

  await page.getByLabel("Username").fill(ADMIN.username);
  const password = page.getByLabel("Password", { exact: true });
  await password.fill("not the password");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toHaveText("Wrong username or password.");
  await shot("login-wrong-password");

  // The eye shows what was typed, and hides it again.
  const reveal = page.getByRole("button", { name: "Show password" });
  await reveal.click();
  await expect(password).toHaveAttribute("type", "text");
  await expect(reveal).toHaveAttribute("aria-pressed", "true");
  await reveal.click();
  await expect(password).toHaveAttribute("type", "password");

  // One failure must not lock the account (the limiter allows 10 per 5 minutes).
  // Not remembered: the cookie ends with the browser.
  const remember = page.getByRole("checkbox", { name: "Remember me" });
  await expect(remember).not.toBeChecked();
  await password.fill(ADMIN.password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(/\/projects$/);
  await expect(page.getByRole("heading", { name: "Projects" })).toBeVisible();
  const session = async () => (await page.context().cookies()).find((c) => c.name.startsWith("stithy_session_"))!;
  expect((await session()).expires).toBe(-1);

  // Remembered: a lasting cookie, and the box stays ticked next time on this device.
  await page.context().clearCookies();
  await page.goto("/login");
  await remember.check();
  await page.getByLabel("Username").fill(ADMIN.username);
  await password.fill(ADMIN.password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).not.toHaveURL(/\/login/);
  expect((await session()).expires).toBeGreaterThan(Date.now() / 1000 + 13 * 86_400);
  await page.context().clearCookies();
  await page.goto("/login");
  await expect(remember).toBeChecked();
  await shot("login-remember-me");
});

test("with a phone's keyboard open, every field and the button stay in view", async ({ page, shot }) => {
  // A phone with its keyboard open (with a number row): 335px of the page left to see.
  await page.setViewportSize({ width: 390, height: 335 });
  await page.goto("/login");

  const username = page.getByLabel("Username");
  const password = page.getByLabel("Password", { exact: true });
  const fields = [username, password, page.getByRole("checkbox", { name: "Remember me" }), page.getByRole("button", { name: "Sign in" })];

  for (const field of fields) await expect(field).toBeInViewport({ ratio: 1 });
  await expect(page.locator("form").getByText("stithy", { exact: true })).toBeInViewport({ ratio: 1 });
  expect(await page.evaluate(() => document.scrollingElement!.scrollTop)).toBe(0);
  await shot("login-keyboard-open");

  // The keyboard's own key moves on and signs in.
  await expect(username).toHaveAttribute("enterkeyhint", "next");
  await expect(password).toHaveAttribute("enterkeyhint", "go");
  await username.fill(ADMIN.username);
  await password.fill(ADMIN.password);
  await password.press("Enter");
  await expect(page).not.toHaveURL(/\/login/);
});

test("with the keyboard reported by the VirtualKeyboard API (Chromium on HTTPS), the form moves up too", async ({ page }) => {
  // There the page keeps its height and the keyboard covers its bottom: a
  // stand-in for the API, with a keyboard over the lower 480px of 390x844.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    const keyboard = Object.assign(new EventTarget(), { overlaysContent: false, boundingRect: new DOMRect(0, 844, 390, 0) });
    Object.defineProperty(navigator, "virtualKeyboard", { value: keyboard });
    document.addEventListener("focusin", () => {
      keyboard.boundingRect = new DOMRect(0, 364, 390, 480);
      keyboard.dispatchEvent(new Event("geometrychange"));
    });
  });
  await page.goto("/login");
  const button = page.getByRole("button", { name: "Sign in" });
  const bottom = () => button.evaluate((element) => element.getBoundingClientRect().bottom);
  // In the middle of the page, below where the keyboard will be.
  expect(await bottom()).toBeGreaterThan(364);

  await page.getByLabel("Username").focus();
  await expect.poll(bottom).toBeLessThanOrEqual(364);
});

test("API calls without a session are refused", async ({ request }) => {
  const response = await request.get("/api/projects");
  expect(response.status()).toBe(401);
});
