import { expect, isPhone, test } from "./fixtures";

// Settings: a short index, each entry a page of its own.

test("the settings index leads to each page and back", async ({ page, shot }) => {
  await page.goto("/settings");
  const index = page.getByRole("navigation", { name: "Settings pages" });
  await expect(index.getByRole("link").first()).toBeVisible();
  // The plugins' pages come with their own request: under load, after the rest.
  await expect(index.getByRole("link", { name: /^Workflow health/ })).toBeVisible();
  const names = (await index.getByRole("link").allTextContents()).map((t) => t.split(" · ")[0]);
  // Plugins are kept in the marketplace; Settings → Plugins is about other people's and waits for them.
  expect(names.slice(0, 6)).toEqual(["Account", "Notifications", "Agents", "System", "Marketplace", "Users"]);
  // The plugins' pages after them.
  expect(names).toEqual(expect.arrayContaining(["Usage", "Workflow health"]));
  await shot("settings-index");

  const pages = [
    { link: /^Account/, url: /\/account$/, title: "Account", shows: page.getByRole("button", { name: "Log out" }) },
    { link: /^Notifications/, url: /\/settings\/notifications$/, title: "Notifications", shows: page.getByRole("region", { name: "Email" }) },
    { link: /^Agents/, url: /\/settings\/agents$/, title: "Agents", shows: page.getByRole("heading", { name: "PRICES" }) },
    { link: /^System/, url: /\/settings\/system$/, title: "System", shows: page.getByText("Sandbox", { exact: true }) },
    { link: /^Marketplace/, url: /\/marketplace\/all$/, title: "Marketplace", shows: page.getByRole("navigation", { name: "Categories" }) },
    { link: /^Usage/, url: /\/apps\/usage\/across$/, title: "Usage", shows: null },
    { link: /^Workflow health/, url: /\/apps\/workflow-health\/across$/, title: "Workflow health", shows: null },
  ];

  for (const p of pages) {
    await index.getByRole("link", { name: p.link }).click();
    await expect(page).toHaveURL(p.url);
    await expect(page.getByRole("heading", { level: 1, name: p.title, exact: true })).toBeVisible();

    if (p.shows) await expect(p.shows.first()).toBeVisible();

    await page.getByRole("button", { name: "Back", exact: true }).click();
    await expect(page).toHaveURL(/\/settings$/);
  }

  // The agents page: ready-made agents, those without a terminal (for admins), profiles, models and prices; the system page: the harnesses too.
  await page.goto("/settings/agents");
  await expect(page.locator("h2[id]")).toHaveText(["AGENTS", "AGENTS WITHOUT A TERMINAL", "PROFILES", "MODELS", "USAGE LIMITS", "PRICES"]);
  await shot("settings-agents");
  await page.goto("/settings/system");
  await expect(page.getByRole("heading", { name: "HARNESSES" })).toBeVisible();
  await expect(page.getByText("Sandbox", { exact: true })).toBeVisible();
  await expect(page.getByText("Looking for the harnesses…")).toBeHidden();
  await shot("settings-system");
});

test("links to the sections of the old settings page arrive at their page", async ({ page }) => {
  for (const [hash, url] of [
    ["notifications", /\/settings\/notifications$/],
    ["agents", /\/settings\/agents$/],
    ["models", /\/settings\/agents#models$/],
    ["system", /\/settings\/system$/],
    ["account", /\/account$/],
  ] as const) {
    await page.goto(`/settings#${hash}`);
    await expect(page).toHaveURL(url);
  }

  await expect(page.getByRole("heading", { level: 1, name: "Account" })).toBeVisible();
});

test("the command palette opens each settings page", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/board`);
  await expect(page.getByRole("link", { name: "Project settings" })).toBeVisible();
  // Search: in the top bar, or in a phone's bar at the bottom.
  await page.getByRole("button", { name: /^Search or run a command/ }).click();
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox").fill("prices");
  await palette.getByRole("option", { name: "Agents" }).click();
  await expect(page).toHaveURL(/\/settings\/agents$/);

  await page.keyboard.press("Control+k");
  await palette.getByRole("combobox").fill("sandbox");
  await expect(palette.getByRole("option", { name: "System" })).toBeVisible();
  await palette.getByRole("option", { name: "Project settings" }).click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/settings$`));
});

test("a project's settings: general, connections, sandbox, assistant, the plugins' (budget, knowledge)", async ({ page, project, shot }) => {
  await page.goto(`/p/${project.id}/settings`);

  // No Members on a server of one (team/ has them); the plugins' parts:
  // Budgets' and Knowledge's come with Stithy.
  await expect(page.locator("h2#members")).toHaveCount(0);
  await expect(page.locator("h2#plugin-knowledge-settings")).toBeVisible();
  const headings = await page.locator("h2[id]").allTextContents();
  expect(headings.slice(0, 5)).toEqual(["GENERAL", "CONNECTIONS", "LABELS", "SANDBOX", "ASSISTANT"]);
  expect(headings.slice(5)).toContain("BUDGET");
  expect(headings.slice(6)).toContain("KNOWLEDGE");
  await expect(page.frameLocator('iframe[title="Budget, a view of Budgets"]').getByRole("form", { name: "Budget" })).toBeVisible();
  await expect(page.frameLocator('iframe[title="Knowledge, a view of Knowledge"]').getByRole("form", { name: "Knowledge" })).toBeVisible();
  await shot("project-settings");

  for (const section of ["connections", "sandbox", "assistant", "plugin-budgets-settings", "plugin-knowledge-settings"]) {
    await page.goto(`/p/${project.id}/settings#${section}`);
    await expect(page.locator(`#${section}`)).toBeInViewport();
  }

  // The menu beside the sections (wide screens) marks the one picked, and the one scrolled to.
  if (!isPhone(page)) {
    await page.goto(`/p/${project.id}/settings`);
    const menu = page.getByRole("navigation", { name: "Project settings sections" });

    for (const name of ["Budget", "Connections", "Assistant"]) {
      await menu.getByRole("link", { name, exact: true }).click();
      await expect(menu.getByRole("link", { name, exact: true })).toHaveAttribute("aria-current", "location");
    }

    // Scrolled back up by the reader: General again.
    await page.mouse.move(700, 500);
    await page.mouse.wheel(0, -5000);
    await expect(menu.getByRole("link", { name: "General", exact: true })).toHaveAttribute("aria-current", "location");
  }
});

test("the palette finds the workflow by its library, and says which Agents is the settings page", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/board`);
  // Once the page is there: a key pressed before reaches nothing.
  await expect(page.getByRole("link", { name: "Project settings" })).toBeVisible();
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox").fill("library");
  await palette.getByRole("option", { name: "Workflow" }).click();
  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/workflow`));

  await page.keyboard.press("Control+k");
  await palette.getByRole("combobox").fill("agents");
  await expect(palette.getByRole("option", { name: "Agents", exact: true })).toHaveCount(1);
  await expect(palette.getByRole("option", { name: "Agents Settings", exact: true })).toHaveCount(1);
});

test("the setting to continue after a usage limit", async ({ page, api }) => {
  // A setting of the admin both devices' tests share: toggled by one of them only.
  test.skip(isPhone(page), "the desktop test toggles the shared admin's setting");
  await page.goto("/settings/agents");
  const check = page.getByRole("checkbox", { name: /Continue when the limit resets/ });
  await expect(check).toBeChecked();
  await check.uncheck();
  await expect.poll(() => api.call<boolean | null>("GET", "/prefs/continue_after_limit")).toBe(false);
  await check.check();
  await expect.poll(() => api.call<boolean | null>("GET", "/prefs/continue_after_limit")).toBe(true);
});

test("a picture on one's account shows in place of the initials, and goes again", async ({ page }) => {
  // One admin for both devices' tests: its picture is changed by one of them only.
  test.skip(isPhone(page), "the desktop test changes the shared admin's picture");
  // Transparent: nothing of the circle or the initials shows through it.
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=", "base64");
  await page.goto("/account");
  const header = page.getByRole("main");
  await header.getByLabel("Picture").setInputFiles({ name: "me.png", mimeType: "image/png", buffer: png });
  // Made a small square, sent, and shown.
  const picture = header.locator('img[src*="/avatar?v="]').first();
  await expect(picture).toBeVisible();
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(256);
  const circle = picture.locator("..");
  await expect.poll(() => circle.evaluate((e) => getComputedStyle(e).backgroundColor)).toBe("rgba(0, 0, 0, 0)");
  await expect(circle).toHaveText("");
  await expect(page.getByRole("button", { name: "Change picture" })).toBeVisible();
  // The picture's: the account's runners below have one each too.
  await header.getByRole("button", { name: "Remove" }).first().click();
  await expect(page.getByRole("button", { name: "Add a picture" })).toBeVisible();
  await expect(header.locator('img[src*="/avatar?v="]')).toHaveCount(0);
});
