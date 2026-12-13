import { expect, test } from "../fixtures";

// The settings index where several people sign in: Stithy's pages with
// Users, then Automation runs (a page of the Automations plugin), each a page of its own.

test("the settings index has Users and Automation runs", async ({ page, shot }) => {
  await page.goto("/settings");
  const index = page.getByRole("navigation", { name: "Settings pages" });
  await expect(index.getByRole("link")).toHaveText([/^Account/, /^Notifications/, /^Agents/, /^System/, /^Marketplace/, /^Plugins/, /^Users/, /^Automation runs/, /^Budgets/, /^Usage/, /^Workflow health/]);
  await shot("team-settings-index");

  for (const p of [
    { link: /^Users/, url: /\/settings\/users$/, title: "Users" },
    { link: /^Automation runs/, url: /\/apps\/automations\/runs$/, title: "Automation runs" },
  ]) {
    await index.getByRole("link", { name: p.link }).click();
    await expect(page).toHaveURL(p.url);
    await expect(page.getByRole("heading", { level: 1, name: p.title, exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Back" }).click();
    await expect(page).toHaveURL(/\/settings$/);
  }

  // The command palette knows them too.
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox").fill("runs");
  await palette.getByRole("option", { name: /Automation runs/ }).click();
  await expect(page).toHaveURL(/\/apps\/automations\/runs$/);
});
