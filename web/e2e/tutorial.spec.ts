import { existsSync } from "node:fs";

import type { Page } from "@playwright/test";

import { expect, isPhone, test, turnView } from "./fixtures";
import { ownDaemon } from "./own-daemon";

// The tutorial, as a new user without projects: it makes the example project
// and walks one task from start to done with the demo agent (built into
// stithyd, so no fake harness). The walk keeps the tour in step with the UI:
// each screen has to find what it points at, and has to complete by doing
// what it says, none skipped. A UI change that renames a button or moves a
// field a step relies on fails here, naming the step; so does a new step this
// walk doesn't know how to do yet.
// Its progress is per user: each test runs its own daemon, so the tour
// doesn't show up in other tests.

/** What a user does on each screen (`item` or `item:screen`), unless it's a Next. */
type Action = (page: Page) => Promise<void>;

const visible = (page: Page, role: Parameters<Page["getByRole"]>[0], name: string | RegExp, exact = false) =>
  page.getByRole(role, { name, exact }).locator("visible=true").first();

const press = async (page: Page, name: string) => {
  await visible(page, "button", name, true).click();
  const dialog = page.getByRole("dialog", { name });

  // The confirmation may open a moment after the click: wait for it a little, not only look.
  const confirm = await dialog.waitFor({ timeout: 3_000 }).then(() => true, () => false);

  if (confirm) await dialog.getByRole("button", { name, exact: true }).click();
};

const actions = new Map<string, Action>(Object.entries({
  // The board's Whose turn is a plugin's frame.
  "open-task": (page) => turnView(page).getByRole("link", { name: "Fix the item counter" }).locator("visible=true").first().click(),
  start: (page) => press(page, "Start planning"),
  permission: (page) => visible(page, "button", "Allow", true).click(),
  "plan:0": (page) => press(page, "Approve plan"),
  build: async () => {},
  "changes:0": (page) => page.getByRole("tab", { name: "Changes" }).first().click(),
  "changes:1": (page) => visible(page, "button", /todo\.js/).click(),
  "changes:2": async (page) => {
    const line = page.locator('button[aria-label^="Select line"]').filter({ visible: true });

    // The line with countLabel: its row holds the number button.
    const rows = await line.evaluateAll((buttons) =>
      buttons.map((b) => (b.parentElement?.parentElement?.textContent?.includes("countLabel") ? b.getAttribute("aria-label") : null)),
    );

    await page.getByRole("button", { name: rows.find((r) => r)! }).click();
  },
  "changes:3": async (page) => {
    await page.getByRole("button", { name: "Comment", exact: true }).click();
    await page.getByRole("textbox", { name: "Comment" }).fill("Say ‘All done!’ when nothing is left");
    await page.getByRole("button", { name: "Add comment" }).click();
  },
  "feedback:0": (page) => visible(page, "button", /^Send \d+ comments?$/).click(),
  "feedback:1": async () => {},
  accept: (page) => press(page, "Accept"),
  // Opening the agent list is the step; closing it shows the last card.
  pill: async (page) => {
    await page.locator('[aria-label^="Agents:"]').filter({ visible: true }).first().click();
    await expect(page.getByRole("dialog", { name: "Agents" })).toBeVisible();
    // The tour notices it within a moment; then the list may close.
    await expect
      .poll(async () => {
        // SAFETY: the tutorial preference, TutorialState in the web app.
        const state = (await (await page.request.get("/api/prefs/tutorial")).json()) as { item: string };

        return state.item;
      })
      .not.toBe("pill");
    await page.keyboard.press("Escape");
  },
}));

const tour = (page: Page) => page.getByRole("region", { name: "Tutorial" });

/** What the tutorial's card hides: controls under it, and the terminal (more than a sliver). */
const hidden = (page: Page) =>
  page.evaluate(() => {
    const card = document.querySelector("[data-tutorial][data-step]")?.getBoundingClientRect();

    if (!card) return [];

    const area = (r: DOMRect) => {
      const w = Math.min(r.right, card.right) - Math.max(r.left, card.left);
      const h = Math.min(r.bottom, card.bottom) - Math.max(r.top, card.top);

      return w > 0 && h > 0 ? w * h : 0;
    };

    return [...document.querySelectorAll("button, a[href], input, textarea, select, [role='tab'], .xterm")].flatMap((el) => {
      const r = el.getBoundingClientRect();

      if (el.closest("[data-tutorial]") || r.width === 0 || r.height === 0 || getComputedStyle(el).visibility === "hidden") return [];
      const share = area(r) / (r.width * r.height);

      return share > (el.matches(".xterm") ? 0.1 : 0.5) ? [`${el.tagName.toLowerCase()} ${el.getAttribute("aria-label") ?? el.textContent?.trim().slice(0, 30) ?? ""}`] : [];
    });
  });

test("every tutorial step finds what it points at and completes", async ({ browser, page: adminPage, shot }) => {
  test.setTimeout(300_000);
  const { page, api, close } = await ownDaemon(browser, adminPage);
  const card = page.locator("[data-tutorial][data-step]");
  const end = tour(page).filter({ hasText: "That's the tour" });

  await page.goto("/projects");
  await page.getByRole("button", { name: "Start the tutorial" }).click();
  await expect(tour(page)).toContainText("The example project");
  const example = (await api.call<{ id: string; path: string; tutorial: boolean }[]>("GET", "/projects")).find((p) => p.tutorial)!;
  expect(existsSync(`${example.path}/todo.js`)).toBe(true);
  await shot("tutorial-start", page);

  const seen: string[] = [];

  for (;;) {
    await expect(card.or(end)).toBeVisible({ timeout: 90_000 });

    if (await end.isVisible()) break;
    const step = (await card.getAttribute("data-step"))!;
    const item = step.split(":")[0]!;
    expect(seen, `the tour came back to ${step}`).not.toContain(step);
    seen.push(step);

    // What the step points at is on the page.
    if ((await card.getAttribute("data-target")) !== "none") {
      await expect(card, `${step} finds what it points at`).toHaveAttribute("data-target", "found");
    }


    // The first step that waits on a phone asks to fold the card first.
    if (await tour(page).filter({ hasText: "Waiting for you to fold it" }).isVisible()) {
      await tour(page).getByRole("button", { name: "Fold the tutorial" }).click();
    }

    const action = actions.get(step) ?? actions.get(item);

    // The card leaves the terminal, text fields and all but a couple of
    // controls in sight. (On a phone, a step only read and left with Next
    // takes the screen's half; one acted on is folded to a line.)
    if (action || !isPhone(page)) {
      await expect
        .poll(async () => {
          const under = await hidden(page);

          return under.some((h) => /^(div|textarea)/.test(h)) || under.length > 2 ? under : [];
        }, `${step} keeps clear of the page`)
        .toEqual([]);
    }

    const next = tour(page).getByRole("button", { name: "Next" });

    if (action) {
      await action(page).catch((e: Error) => {
        throw new Error(`the tutorial's step ${step} can't be done the way it says any more: ${String(e).split("\n")[0]}`);
      });
    } else if (await next.isVisible()) {
      await next.click();
    } else {
      throw new Error(`the tutorial's step ${step} waits for something this test doesn't do: add it to the actions`);
    }

    // It moves on by itself (or with Next) to another screen.
    await expect(card.or(end), `${step} completes`).not.toHaveAttribute("data-step", step, { timeout: 90_000 });
  }

  // Every item done, none of them skipped; then what to read next.
  await tour(page).getByRole("button", { name: "Overview" }).click();
  const overview = page.getByRole("dialog", { name: "Tutorial overview" });
  await expect(overview).toContainText("11 of 11 done");
  await expect(overview.getByText("skipped")).toHaveCount(0);
  const readOn = overview.getByRole("region", { name: "Read on" });
  await expect(readOn.getByRole("link", { name: "Workflows" })).toHaveAttribute("href", /\/docs\/workflows$/);
  await readOn.getByRole("checkbox", { name: "Workflows: read" }).check();
  await expect(readOn.getByRole("checkbox", { name: "Workflows: read" })).toBeChecked();
  await shot("tutorial-overview", page);

  // Restart: a fresh example project, as the old one's task is done; the old one goes.
  await overview.getByRole("button", { name: "Restart" }).click();
  await expect(overview).toHaveCount(0);
  await expect(tour(page)).toContainText("The example project");
  // (Its folder's name may come back for the new one.)
  await expect.poll(async () => (await api.call<{ id: string }[]>("GET", "/projects")).some((p) => p.id === example.id)).toBe(false);
  const fresh = (await api.call<{ id: string; path: string; tutorial: boolean }[]>("GET", "/projects")).find((p) => p.tutorial)!;
  expect(fresh.id).not.toBe(example.id);
  await expect(page).toHaveURL(new RegExp(`/p/${fresh.id}/board`));
  await tour(page).getByRole("button", { name: "Overview" }).click();
  await expect(overview).toContainText("0 of 11 done");

  // Deleting the example project ends the tutorial and removes its folder.
  await overview.getByRole("button", { name: "Delete example project" }).click();
  await overview.getByRole("button", { name: "Delete it" }).click();
  await expect(overview).toHaveCount(0);
  await expect.poll(() => existsSync(fresh.path)).toBe(false);
  await expect.poll(async () => (await api.call<unknown[]>("GET", "/projects")).length).toBe(0);
  await close();
});

test("the tutorial pauses and resumes, and two tabs don't undo each other", async ({ browser, page: adminPage, shot }) => {
  const { page, api, close } = await ownDaemon(browser, adminPage);

  await page.goto("/projects");
  await page.getByRole("button", { name: "Start the tutorial" }).click();
  await expect(tour(page)).toContainText("The example project");

  // Paused: the pill resumes it on the same step, after a reload too.
  await tour(page).getByRole("button", { name: "Pause the tutorial" }).click();
  await expect(tour(page)).toHaveCount(0);
  await page.reload();
  const resume = page.getByRole("button", { name: /Resume the tutorial \(\d+ of 11 done\)/ });
  await expect(resume).toBeVisible();
  await shot("tutorial-paused", page);
  await resume.click();
  await expect(tour(page)).toContainText("The example project");

  const other = await page.context().newPage();

  await other.goto(page.url());
  await expect(tour(other)).toContainText("The example project");

  const tick = async (tab: Page, title: string) => {
    await tour(tab).getByRole("button", { name: "Overview" }).first().click();
    const overview = tab.getByRole("dialog", { name: "Tutorial overview" });

    // No check(): it reads the box right after the click, and the tick shows a few milliseconds
    // later (the box follows the stored progress, which React Query hands on in its next task).
    await overview.getByRole("checkbox", { name: `${title}: done` }).click();
    await expect(overview.getByRole("checkbox", { name: `${title}: done` })).toBeChecked();
    await tab.keyboard.press("Escape");
  };

  await tick(page, "Finish the task");
  await tick(other, "Agents at a glance");
  // Both are kept on the server, and each tab shows the other's.
  await expect
    .poll(async () => (await api.call<{ ticked: string[] }>("GET", "/prefs/tutorial")).ticked.length)
    .toBe(2);
  await page.bringToFront();
  await tour(page).getByRole("button", { name: "Overview" }).first().click();
  const overview = page.getByRole("dialog", { name: "Tutorial overview" });
  await expect(overview.getByRole("checkbox", { name: "Agents at a glance: done" })).toBeChecked();
  await expect(overview).toContainText("2 skipped");
  await other.close();

  // Deleting the example project, from its settings say, ends the tutorial too.
  const { project_id } = await api.call<{ project_id: string }>("GET", "/prefs/tutorial");

  await api.call("DELETE", `/projects/${project_id}`);
  expect(await api.call("GET", "/prefs/tutorial")).toBeNull();
  await close();
});
