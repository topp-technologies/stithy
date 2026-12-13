import { choose, expect, openLane, test, workflowTool } from "./fixtures";

// Your own library: a workflow kept as a template, columns kept as a block
// (saved from the editor), used in another workflow, and kept in the
// marketplace's Workflows and Blocks (renamed, removed, carried as files).

interface Wf {
  name: string;
  states: { id: string; name: string }[];
  origins?: { kind: string; id: string }[];
}

interface Entry {
  id: string;
  name: string;
  kind: string;
  shared: boolean;
}

test("save a column as a block and a workflow as a template, replace one, use the block elsewhere, and keep them in the marketplace", async ({ page, project, api, shot }) => {
  const suffix = `${process.pid}-${test.info().project.name}`;
  const blockName = `My PR ${suffix}`;
  const templateName = `My flow ${suffix}`;
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose<Wf>("ai_review", "pull_request"));

  // The Pull request column as a block; what stays behind is shown before saving.
  await page.goto(`/p/${project.id}/workflow`);
  await workflowTool(page, "Save to library");
  const dialog = page.getByRole("dialog", { name: "Save to library" });
  await dialog.getByRole("tab", { name: "Some columns" }).click();
  const save = dialog.getByRole("form", { name: "Save columns as a block" });
  await choose(save.getByLabel("First column"), "Pull request");
  await choose(save.getByLabel("Last column"), "Pull request");
  await expect(save.getByRole("group", { name: "What stays in this workflow" })).toBeHidden();
  await save.getByLabel("Name").fill(blockName);
  await save.getByLabel("Description").fill("Push, open the PR, answer the comments");
  await save.getByRole("button", { name: "Save block" }).click();
  await expect(save.getByRole("status")).toHaveText(`Saved ${blockName}.`);

  // The same name again takes its place, once you say so.
  // The form is empty again after saving.
  await expect(save.getByLabel("Name")).toHaveValue("");
  await save.getByLabel("Name").fill(blockName);
  await save.getByLabel("Description").fill("Opens the pull request");
  await save.getByRole("button", { name: "Save block" }).click();
  await page.getByRole("dialog", { name: `Your library already has a block named “${blockName}”.` }).getByRole("button", { name: "Replace" }).click();
  await expect(save.getByRole("status")).toHaveText(`Replaced ${blockName}.`);

  // And the whole workflow as a template.
  await dialog.getByRole("tab", { name: "This workflow" }).click();
  const saveTemplate = dialog.getByRole("form", { name: "Save this workflow in the library" });
  await saveTemplate.getByLabel("Name").fill(templateName);
  await saveTemplate.getByRole("button", { name: "Save workflow" }).click();
  await expect(saveTemplate.getByRole("status")).toHaveText(`Saved ${templateName}.`);
  await shot("library-save");
  await dialog.getByRole("button", { name: "Close" }).first().click();

  // Another workflow takes the block after its review, from Add block.
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose<Wf>("plan", "review"));
  await page.reload();
  await expect(page.locator(".react-flow__node-lane", { hasText: "Code review" })).toBeVisible();
  await workflowTool(page, "Add block");
  const adding = page.getByRole("dialog", { name: "Add a block" });
  await adding.getByRole("radio", { name: new RegExp(blockName) }).click();
  await expect(adding.getByLabel("After column")).toHaveText(/Code review/);
  await adding.getByRole("button", { name: `Add ${blockName}` }).click();
  await expect(adding).toBeHidden();
  await expect(page.locator(".react-flow__node-lane", { hasText: "Pull request" })).toBeVisible();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();

  const entries = await api.call<Entry[]>("GET", "/templates");
  const block = entries.find((e) => e.name === blockName)!;
  const template = entries.find((e) => e.name === templateName)!;
  expect([block.shared, template.shared]).toEqual([false, false]);
  const mine = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  expect(mine.origins!.some((o) => o.id === block.id)).toBe(true);

  // The marketplace keeps them: the block under Blocks, with no versions (they come with sharing).
  await page.goto("/marketplace/blocks");
  const yours = page.getByRole("region", { name: "Your library" });
  const card = yours.getByRole("listitem", { name: blockName, exact: true });
  await expect(card).toContainText("Opens the pull request");
  await expect(card).not.toContainText("v1");
  await expect(yours.getByRole("listitem", { name: blockName, exact: true })).toHaveCount(1);

  // The template comes back under a new name from its file; renamed and removed there.
  const file = await api.call<object>("GET", `/templates/${template.id}/export`);
  const copyName = `${templateName} copy`;
  await api.call("POST", "/templates/import", { file, name: copyName });
  await page.goto("/marketplace/workflows");
  await expect(yours.getByRole("listitem", { name: templateName, exact: true })).toBeVisible();
  await shot("library-mine");
  const copy = yours.getByRole("listitem", { name: copyName });
  await copy.getByRole("button", { name: "Rename" }).click();
  await copy.getByLabel("Name").fill(`${copyName} 2`);
  await copy.getByRole("button", { name: "Save name" }).click();
  const renamed = yours.getByRole("listitem", { name: `${copyName} 2` });
  await renamed.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("dialog", { name: `Remove “${copyName} 2” from your library?` }).getByRole("button", { name: "Remove" }).click();
  await expect(renamed).toHaveCount(0);

  await api.call("DELETE", `/templates/${block.id}`);
  await api.call("DELETE", `/templates/${template.id}`);
});

test("your templates are offered in New workflow, your blocks in Add block", async ({ page, project, api }) => {
  const suffix = `${process.pid}-${test.info().project.name}`;
  const flow = await api.compose<Wf>("ai_review", "pull_request");
  const template = await api.call<{ entry: Entry }>("POST", "/templates", { kind: "workflow", name: `Flow ${suffix}`, workflow: flow });
  const pr = flow.states.find((s) => s.name === "Pull request")!.id;
  const block = await api.call<{ entry: Entry }>("POST", "/templates", { kind: "block", name: `PR ${suffix}`, workflow: flow, first: pr, last: pr });
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose<Wf>("plan", "review"));

  await page.goto(`/p/${project.id}/workflow`);
  await page.getByRole("button", { name: "New workflow" }).click();
  const create = page.getByRole("dialog", { name: "New workflow" });
  await choose(create.getByLabel("Start from"), `“Flow ${suffix}” from your library`);
  await expect(create.getByRole("list", { name: "Columns" })).toContainText("Pull request");
  await create.getByLabel("Name").fill(`From template ${suffix}`);
  await create.getByRole("button", { name: "Add workflow" }).click();
  await expect(create).toBeHidden();

  await workflowTool(page, "Add block");
  const adding = page.getByRole("dialog", { name: "Add a block" });
  await adding.getByRole("radio", { name: new RegExp(`PR ${suffix}`) }).click();
  await expect(adding.getByRole("button", { name: `Add PR ${suffix}` })).toBeEnabled();
  await page.keyboard.press("Escape");

  // A copy of any of the project's workflows, not only the one open.
  await page.getByRole("button", { name: "New workflow" }).click();
  await choose(create.getByLabel("Start from"), "A copy of Plan → Build → Review");
  await expect(create.getByRole("list", { name: "Columns" })).toContainText("Plan review");

  await api.call("DELETE", `/templates/${template.entry.id}`);
  await api.call("DELETE", `/templates/${block.entry.id}`);
});

test("saving a template with unsaved changes in the editor says it takes them", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/workflow`);
  await workflowTool(page, "Save to library");
  const dialog = page.getByRole("dialog", { name: "Save to library" });
  const saveTemplate = dialog.getByRole("form", { name: "Save this workflow in the library" });
  await expect(saveTemplate).toBeVisible();
  await expect(saveTemplate.getByRole("note")).toHaveCount(0);
  await dialog.getByRole("button", { name: "Close" }).first().click();

  await (await openLane(page, "Backlog")).getByLabel("Name").fill("Inbox");
  await workflowTool(page, "Save to library");
  await expect(saveTemplate.getByRole("note")).toHaveText("The editor has unsaved changes: this saves the workflow as it shows it, with them.");
});
