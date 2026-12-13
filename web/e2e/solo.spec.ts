import { expect, test, turnView, workflowTool } from "./fixtures";

// A server of one: what is about other people waits for a second person.
// Users is there for the admin, to add them (team/ has the rest).

test("the team's parts wait for a second person", async ({ page, project, shot }) => {
  await page.goto("/settings");
  const links = page.getByRole("navigation", { name: "Settings pages" });
  await expect(links.getByRole("link", { name: /^Users/ })).toBeVisible();
  await expect(links.getByRole("link", { name: /Workflow health/ })).toBeVisible();
  await expect(links.getByRole("link", { name: /Automation runs/ })).toBeVisible();
  // Budgets per person are about other people.
  await expect(links.getByRole("link", { name: /^Budgets/ })).toHaveCount(0);
  await shot("solo-settings-index");

  await page.goto(`/p/${project.id}/settings`);
  await expect(page.frameLocator('iframe[title="Budget, a view of Budgets"]').getByRole("form", { name: "Budget" })).toBeVisible();
  await expect(page.locator("#members")).toHaveCount(0);
  await expect(page.getByText("Budgets per person")).toHaveCount(0);

  await page.goto(`/p/${project.id}/workflow`);
  await workflowTool(page, "Save to library");
  const library = page.getByRole("dialog", { name: "Save to library" });
  await expect(library.getByRole("form", { name: "Save this workflow in the library" })).toBeVisible();
  await expect(library.getByRole("tab", { name: "Shared" })).toHaveCount(0);
});

test("a company's own trackers are among those to connect", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/settings#connections`);
  await page.getByRole("button", { name: "Add a connection" }).click();
  const dialog = page.getByRole("dialog", { name: "Add a connection" });
  const trackers = dialog.getByRole("radiogroup", { name: "Tracker" });

  await expect(trackers.getByRole("radio", { name: "Bitbucket" })).toBeVisible();
  await trackers.getByRole("radio", { name: "Jira", exact: true }).click();
  await expect(dialog.getByLabel("Email")).toBeVisible();
  await trackers.getByRole("radio", { name: "Jira Data Center" }).click();
  await expect(dialog.getByLabel("Token")).toBeVisible();
});

test("nothing about other people shows on a server of one", async ({ page, project, api }) => {
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Alone" });
  await page.goto(`/p/${project.id}`);
  await expect(turnView(page).getByRole("link", { name: "Alone" }).first()).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Person" })).toHaveCount(0);
  await page.getByRole("button", { name: "New task" }).first().click();
  await expect(page.getByRole("dialog").getByText("Assign")).toHaveCount(0);
  await page.keyboard.press("Escape");

  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await expect(page.getByRole("heading", { name: "Alone" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Assign/ })).toHaveCount(0);
});
