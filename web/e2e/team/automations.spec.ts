import type { Page } from "@playwright/test";

import { choose, expect, isPhone, test, type Api, type RequestBody } from "../fixtures";

// Automations for a team: asking first,
// whom one runs as, the runs page, the team library.

interface Saved {
  automation: { id: string };
  token: string | null;
}

const automations = (page: Page) => page.frameLocator('iframe[title="Automations, a view of Automations"]');

/** Automations' API, as its page calls it; the person has let it act as them. */
async function auto<T = null>(api: Api, projectId: string, method: string, path: string, body?: RequestBody): Promise<T> {
  await api.call("PUT", "/plugins/automations/delegation", { scopes: ["tasks.read", "tasks.write", "agents.start", "code.write"] });

  return api.call<T>("POST", "/plugins/automations/call", { project: projectId, view: "automations", name: "api", args: { method, path, body: body ?? null } });
}

/** A trigger or step, as the flow's JSON has it. */
interface FlowNode {
  type: string;
  cron?: string;
  harness?: string;
  prompt?: string;
  title?: string;
  description?: string;
  labels?: string[];
}

const flow = (trigger: FlowNode, step: FlowNode) => ({
  nodes: [
    { id: "t", x: 0, y: 0, ...trigger },
    { id: "a", x: 300, y: 0, ...step },
  ],
  edges: [{ from: "t", to: "a", on: "done" }],
});

test("a run that asks first waits on the card until approved; the runs page lists it", async ({ page, project, api, shot }) => {
  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "Review on CI",
    enabled: true,
    flow: flow({ type: "webhook" }, { type: "start_session", harness: "claude", prompt: "Say hello" }),
    options: { ask_first: true },
  });

  expect((await page.request.post(`/api/plugins/automations/hooks/run/${saved.token ?? ""}`, { data: "build 12" })).status()).toBe(202);

  await page.goto(`/p/${project.id}/views/automations/automations`);
  const ui = automations(page);
  const card = ui.getByRole("listitem", { name: "Review on CI" });
  await expect(card).toContainText("Asks first");
  const approval = card.getByRole("group", { name: "Approval" });
  await expect(approval).toContainText("Webhook");
  await expect(approval).toContainText("waits for approval");
  await shot("team-automation-approval");
  await approval.getByRole("button", { name: "Approve" }).click();
  await expect(approval).toHaveCount(0);
  await expect(card.getByRole("button", { name: /Last run/ })).toContainText("Done", { timeout: 30_000 });

  // The editor's options keep the switch, with whom it runs as.
  await card.getByRole("button", { name: "Edit" }).click();
  await ui.getByRole("button", { name: "Options" }).click();
  const dialog = ui.getByRole("dialog", { name: "Options" });
  await expect(dialog.getByRole("checkbox", { name: /Ask before each run/ })).toBeChecked();
  await expect(dialog.getByLabel("Runs as")).toContainText("Its author");
  await dialog.getByRole("button", { name: "Done" }).click();

  // Across projects, from the account menu.
  if (isPhone(page)) {
    await page.getByRole("button", { name: "More", exact: true }).click();
    await page.getByRole("dialog", { name: "More" }).getByRole("link", { name: "Automation runs" }).click();
  } else {
    await page.getByRole("button", { name: /^Account menu for/ }).click();
    await page.getByRole("menu", { name: "Account" }).getByRole("menuitem", { name: "Automation runs" }).click();
  }

  await expect(page).toHaveURL(/\/apps\/automations\/runs$/);
  const runs = page.frameLocator('iframe[title="Automation runs, a view of Automations"]');
  // (The other device's test runs as the same admin.)
  const row = runs.getByRole("list", { name: "Runs" }).getByRole("listitem").filter({ hasText: "Review on CI" }).filter({ hasText: project.name });
  await expect(row.first()).toContainText("Done");
  await shot("team-automation-runs-page");
  await choose(runs.getByLabel("State"), "Failed");
  await expect(row).toHaveCount(0);
});

test("an automation goes to the team library and from there into a project, paused", async ({ page, project, api }) => {
  // Its own name: the other device's test fills the same library.
  const name = `Shared triage ${project.name}`;

  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name,
    enabled: true,
    flow: flow({ type: "schedule", cron: "0 9 * * 1" }, { type: "create_task", title: "Triage", description: "", labels: [] }),
  });

  await page.goto(`/p/${project.id}/views/automations/automations`);
  const ui = automations(page);
  await ui.getByRole("listitem", { name }).getByRole("button", { name: "Team library: save it there" }).click();
  await expect(page).toHaveURL(new RegExp(`/library/items\\?category=automations%2Fautomation&project=${project.id}&save=${saved.automation.id}&`));
  await page.getByLabel("Description (optional)").fill("Every Monday");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("status")).toContainText(`Saved “${name}” to the team library.`);
  await page.getByRole("button", { name: "Done" }).click();

  // Back on the page: from the library into the project.
  await expect(ui.getByRole("listitem", { name })).toBeVisible();
  // In the bar above the page, beside New automation.
  await page.getByRole("button", { name: "Team library", exact: true }).click();
  const library = page.getByRole("list", { name: "Automations in the team library" });
  await expect(library).toContainText("On a schedule (0 9 * * 1): creates a task");
  await library.getByRole("button", { name: `Add ${name}` }).click();
  await expect(page).toHaveURL(/\/views\/automations\/automations\?at=/);
  await page.goto(`/p/${project.id}/views/automations/automations`);
  const cards = ui.getByRole("listitem", { name });
  await expect(cards).toHaveCount(2);
  await expect(cards.filter({ hasText: "Paused" })).toHaveCount(1);

  // Tidy the library for the other tests.
  const entries = await api.call<{ id: string; name: string }[]>("GET", "/team-library");

  for (const e of entries.filter((x) => x.name === name)) await api.call("DELETE", `/team-library/${e.id}`);
});
