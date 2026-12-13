import { expect, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";

// Plugins come and go here, so on a daemon of the test's own.
test("the marketplace: by what plugins add, a plugin's page, removing what breaks and installing again with its data", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    // From the settings index (the top bar has it too on wider screens).
    await p.goto("/settings");
    await p.getByRole("navigation", { name: "Settings pages" }).getByRole("link", { name: /^Marketplace/ }).click();
    await expect(p).toHaveURL(/\/marketplace\/all$/);
    const categories = p.getByRole("navigation", { name: "Categories" });
    await expect(categories.getByRole("link", { name: /Coding agents/ })).toContainText("6");

    // One category per plugin: Budgets and Usage under Costs & insight, Knowledge not there (it is under Knowledge & tools).
    await categories.getByRole("link", { name: /^Costs & insight/ }).click();
    await expect(p).toHaveURL(/\/marketplace\/insight$/);
    const insight = p.getByRole("list", { name: "Costs & insight" });
    await expect(insight.getByRole("link", { name: "Budgets", exact: true })).toBeVisible();
    await expect(insight.getByRole("link", { name: "Usage", exact: true })).toBeVisible();
    await expect(insight.getByRole("link", { name: "Knowledge", exact: true })).toHaveCount(0);

    // Knowledge comes with Stithy, installed, and says where it shows.
    await categories.getByRole("link", { name: /^Knowledge & tools/ }).click();
    await expect(p).toHaveURL(/\/marketplace\/knowledge$/);
    const pages = p.getByRole("list", { name: "Knowledge & tools" }).getByRole("listitem");
    // By its name alone.
    const card = (name: string) => pages.filter({ has: p.getByRole("link", { name, exact: true }) });
    await expect(card("Knowledge")).toContainText("Installed");
    await expect(card("Knowledge")).toContainText("Official · Stithy");
    await expect(card("Knowledge")).toContainText("A part of tasks' details");
    await shot("marketplace", p);

    // Search narrows it, in the address too.
    await p.getByRole("searchbox", { name: "Search the marketplace" }).fill("know");
    await expect(p).toHaveURL(/q=know/);
    await expect(card("Knowledge")).toBeVisible();
    await expect(card("Backlog")).toHaveCount(0);

    // An installed plugin's page: what it adds and may do, where it's used, its versions, its log and removing it.
    await card("Knowledge").getByRole("link", { name: "Knowledge", exact: true }).click();
    await expect(p).toHaveURL(/\/marketplace\/plugin\/stithy\/knowledge$/);
    await expect(p.getByRole("region", { name: "What it adds" })).toContainText("A part of tasks' details");
    await expect(p.getByRole("region", { name: "What it may do" })).not.toBeEmpty();
    await expect(p.getByRole("region", { name: "Where it's used" })).toContainText("Nothing depends on it yet.");
    await expect(p.getByRole("region", { name: "Versions" })).toContainText("Installed");
    await shot("marketplace-plugin", p);

    // Removing says what goes and what stays; what it kept stays unless ticked.
    await p.getByRole("button", { name: "More for Knowledge" }).click();
    await p.getByRole("menuitem", { name: "Remove…" }).click();
    const removing = p.getByRole("dialog", { name: "Remove Knowledge?" });
    const report = removing.getByRole("list", { name: "What removing it does" });
    await expect(report).toContainText("Page “");
    await expect(report).toContainText("StaysWhat it keeps");
    await expect(removing.getByRole("checkbox", { name: "Also delete what it kept" })).not.toBeChecked();
    await shot("marketplace-remove", p);
    await removing.getByRole("button", { name: "Remove", exact: true }).click();
    await expect(p).toHaveURL(/\/marketplace\/installed$/);
    await expect(p.getByRole("list", { name: "Installed" }).getByRole("link", { name: "Knowledge", exact: true })).toHaveCount(0);

    // Offered again, with its data from before.
    await p.goto("/marketplace/knowledge");
    const again = card("Knowledge");
    await expect(again).toContainText("Its data from before is kept.");
    // What it may do is asked first: Cancel installs nothing.
    await again.getByRole("button", { name: "Install Knowledge" }).click();
    await p.getByRole("dialog", { name: "Allow Knowledge?" }).getByRole("button", { name: "Cancel" }).click();
    await expect(again.getByRole("button", { name: "Install Knowledge" })).toBeVisible();
    expect((await own.api.call<{ manifest: { id: string } }[]>("GET", "/plugins")).some((x) => x.manifest.id === "knowledge")).toBe(false);
    await again.getByRole("button", { name: "Install Knowledge" }).click();
    await p.getByRole("dialog", { name: "Allow Knowledge?" }).getByRole("button", { name: "Install and allow" }).click();
    await expect(again).toContainText("Installed");

    // Workflows and blocks go into the library; these use Stithy's own steps only.
    await categories.getByRole("link", { name: /^Workflows(?! &)/ }).click();
    const workflows = p.getByRole("list", { name: "Workflows", exact: true }).getByRole("listitem");
    const feature = workflows.filter({ hasText: "Feature" });
    await expect(feature).toContainText("Stithy's own steps only");
    await shot("marketplace-workflows", p);
    await feature.getByRole("button", { name: "Add Feature to my library" }).click();
    await expect(feature).toContainText("In your library");
    await categories.getByRole("link", { name: /^Blocks/ }).click();
    await expect(p.getByRole("list", { name: "Blocks", exact: true })).toContainText("Plan first");

    // Updates: nothing waits; the check reads the catalogs again.
    await categories.getByRole("link", { name: /^Updates/ }).click();
    await expect(p.getByText("Everything is up to date.")).toBeVisible();
    await p.getByRole("button", { name: "Check for updates" }).click();
    await expect(p.getByText(/Stithy: \d+ entries/)).toBeVisible();

    // Opened from a workflow's editor, it leads back there.
    const back = isPhone(page) ? "/settings" : "/projects";
    await p.goto(`/marketplace/automation?back=${encodeURIComponent(back)}&backLabel=the%20workflow`);
    await p.getByRole("link", { name: "Back to the workflow" }).click();
    await expect(p).toHaveURL(new RegExp(`${back}$`));
  } finally {
    await own.close();
  }
});
