import type { FrameLocator, Page } from "@playwright/test";

import { choose, expect, test } from "../fixtures";

// Budgets per person, a part of the Budgets plugin: a person's limit in a
// project (its settings) and across projects (its Budgets page).

const frame = (page: Page, view: string): FrameLocator => page.frameLocator(`iframe[title="${view}, a view of Budgets"]`);

test("a person's limit is set in the project's settings", async ({ page, project, api, shot }) => {
  await page.goto(`/p/${project.id}/settings#plugin-budgets-members`);
  const form = frame(page, "Budgets per person").getByRole("form", { name: "Budgets per person" });
  // By keyboard: the section is near the page's end, where its list opens below the window.
  const add = form.getByRole("combobox", { name: "Add a limit for" });
  await add.press("ArrowDown");
  await add.locator("xpath=ancestor::body").getByRole("option", { name: "admin", exact: true }).press("Enter");
  const limits = form.getByRole("list", { name: "Limits per person" });
  await expect(limits.getByRole("listitem")).toHaveCount(1);
  await limits.getByRole("textbox").fill("7");
  await form.getByRole("checkbox", { name: /Pause their agents/ }).check();
  await form.getByRole("button", { name: "Save" }).click();
  await expect
    .poll(async () => {
      const shown = await api.call<{ limits: { month_usd: number }[] }>("POST", "/plugins/budgets/call", { project: project.id, view: "members", name: "members", args: {} });

      return shown.limits.map((l) => l.month_usd);
    })
    .toEqual([7]);
  await shot("team-budget-members");
  await page.reload();
  await expect(frame(page, "Budgets per person").getByRole("list", { name: "Limits per person" }).getByRole("textbox")).toHaveValue("7");
});

test("an admin sets a person's monthly budget, and they see their own", async ({ page, api, shot }) => {
  const me = await api.call<{ user: { id: string } }>("GET", "/auth/me");

  try {
    await page.goto("/apps/budgets/people");
    const budgets = frame(page, "Budgets");
    await choose(budgets.getByRole("combobox", { name: "Add a budget for" }), "admin");
    const row = budgets.getByRole("form", { name: "admin's monthly budget" });
    await row.getByRole("textbox").fill("5");
    await row.getByRole("checkbox", { name: "Pause" }).check();
    await row.getByRole("button", { name: "Save" }).click();
    const own = budgets.getByRole("region", { name: "Your budget" });
    await expect(own).toContainText("of $5.00, across every project");
    await expect(own).toContainText("your agents pause");
    await shot("team-budget-people");
  } finally {
    await api.call("POST", "/plugins/budgets/call", { view: "people", name: "save_person", args: { person: me.user.id, month_usd: null } });
  }
});
