import { expect, isPhone, test } from "./fixtures";

// A project's tabs that don't fit the top bar go under More: search, the
// marketplace, settings and the account stay on the screen.
test("tabs that don't fit the top bar are under More", async ({ page, project, shot }) => {
  test.skip(isPhone(page), "a phone has the tab bar at the bottom, its other apps under More");
  await page.setViewportSize({ width: 700, height: 800 });
  await page.goto(`/p/${project.id}/board`);

  const bar = page.getByRole("banner");
  const width = 700;

  for (const end of [bar.getByRole("link", { name: "Marketplace" }), bar.getByRole("button", { name: /^Search/ })]) {
    const box = await end.boundingBox();

    expect(box && box.x + box.width).toBeLessThanOrEqual(width);
  }

  // The menu's button says More, or the name of the tab shown when that is under it (Board, here).
  const tabs = bar.getByRole("navigation", { name: "Applications" });
  const more = tabs.getByRole("button");

  await expect(more).toBeVisible();
  await more.click();
  const menu = page.getByRole("menu", { name: "More" });
  const hidden = menu.getByRole("link");

  await expect(hidden.first()).toBeVisible();
  await shot("top-bar-more");

  // A tab from under More is the one shown: More is lit with its name.
  const name = (await hidden.last().innerText()).trim();

  await hidden.last().click();
  await expect(menu).toBeHidden();
  await expect(more).toHaveText(name);

  // Wide enough, every tab is on the bar.
  await page.setViewportSize({ width: 1920, height: 900 });
  await expect(more).toBeHidden();
  await expect(tabs.getByRole("link", { name: "Board" })).toBeVisible();
});
