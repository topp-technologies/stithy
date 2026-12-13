import { e2eEnv } from "../env";
import { choose, expect, test, workflowTool } from "../fixtures";
import { fields, text } from "../../src/parse";

// The shared library: blocks and templates shared on the server,
// one of your own shared, and updating a workflow when one changes.

test("where several people sign in, the team's parts show", async ({ page, project }) => {
  await page.goto("/settings");
  await expect(page.getByRole("link", { name: /Users/ })).toBeVisible();
  await page.goto(`/p/${project.id}/settings`);
  await expect(page.locator("#plugin-budgets-settings")).toBeVisible();
  await expect(page.locator("#members")).toBeVisible();
  await page.goto(`/p/${project.id}/workflow`);
  await workflowTool(page, "Save to library");
  await expect(page.getByRole("dialog", { name: "Save to library" }).getByRole("tab", { name: "Shared" })).toBeVisible();
  await page.goto("/marketplace/workflows");
  await expect(page.getByRole("region", { name: "Shared with you" })).toBeVisible();
});

interface Node {
  id: string;
  state: string;
  type: string;
  label?: string;
}

interface Wf {
  name: string;
  states: { id: string; name: string }[];
  nodes: Node[];
  origins?: { kind: string; id: string; version: number; place?: { nodes: Record<string, string> } }[];
}

interface Entry {
  id: string;
  name: string;
  kind: string;
  version: number;
  can_edit: boolean;
}

test("save a column as a block, use it elsewhere, and take its new version", async ({ page, project, api, browser, shot }) => {
  const suffix = `${process.pid}-${test.info().project.name}`;
  const blockName = `Open a PR ${suffix}`;
  const templateName = `PR flow ${suffix}`;
  const prFlow = await api.compose<Wf>("ai_review", "pull_request");
  await api.call("PUT", `/projects/${project.id}/workflow`, prFlow);

  // The Pull request column as a block; what stays behind is shown before saving.
  await page.goto(`/p/${project.id}/workflow`);
  await workflowTool(page, "Save to library");
  const dialog = page.getByRole("dialog", { name: "Save to library" });
  await dialog.getByRole("tab", { name: "Shared" }).click();
  await dialog.getByRole("tab", { name: "Some columns" }).click();
  const save = dialog.getByRole("form", { name: "Save columns as a block" });
  await choose(save.getByLabel("First column"), "Pull request");
  await choose(save.getByLabel("Last column"), "Pull request");
  await expect(save.getByRole("group", { name: "What stays in this workflow" })).toBeHidden();
  await save.getByLabel("Name").fill(blockName);
  await save.getByLabel("Description").fill("Push, open the PR, answer the comments");
  await save.getByRole("button", { name: "Save block" }).click();
  await expect(save.getByRole("status")).toHaveText(`Saved ${blockName} v1.`);
  // And the whole workflow as a template.
  await dialog.getByRole("tab", { name: "This workflow" }).click();
  const saveTemplate = dialog.getByRole("form", { name: "Save this workflow in the library" });
  await saveTemplate.getByLabel("Name").fill(templateName);
  await saveTemplate.getByRole("button", { name: "Save workflow" }).click();
  await expect(saveTemplate.getByRole("status")).toHaveText(`Saved ${templateName} v1.`);
  // Saving again publishes its next version, with a description of its own.
  await expect(saveTemplate.getByLabel("Description")).toHaveValue("");
  await saveTemplate.getByLabel("Description").fill("AI review, then a pull request");
  await saveTemplate.getByRole("button", { name: "Publish version 2" }).click();
  await expect(saveTemplate.getByRole("status")).toHaveText(`Saved ${templateName} v2.`);
  await dialog.getByRole("button", { name: "Close" }).first().click();

  // The marketplace keeps it under Shared with you, with its version and who added it.
  await page.goto("/marketplace/workflows");
  const shared = page.getByRole("region", { name: "Shared with you" });
  await expect(shared.getByRole("listitem", { name: templateName })).toContainText("AI review, then a pull request");
  await expect(shared.getByRole("listitem", { name: templateName })).toContainText("v2");
  await expect(shared.getByRole("listitem", { name: templateName })).toContainText("by");
  await shot("team-team-library");

  // Another workflow takes the block after its review, from Add block.
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose<Wf>("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);
  await expect(page.locator(".react-flow__node-lane", { hasText: "Code review" })).toBeVisible();
  await workflowTool(page, "Add block");
  const adding = page.getByRole("dialog", { name: "Add a block" });
  await adding.getByRole("radio", { name: new RegExp(`${blockName} · shared`) }).click();
  await expect(adding.getByLabel("After column")).toHaveText(/Code review/);
  await adding.getByRole("button", { name: `Add ${blockName}` }).click();
  await expect(adding).toBeHidden();
  await expect(page.locator(".react-flow__node-lane", { hasText: "Pull request" })).toBeVisible();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();

  const entries = await api.call<Entry[]>("GET", "/team-library");
  const block = entries.find((e) => e.name === blockName)!;
  const template = entries.find((e) => e.name === templateName)!;
  const mine = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  const origin = mine.origins!.find((o) => o.id === block.id)!;
  expect(origin.version).toBe(1);
  // This project renames the reply button.
  const reply = origin.place!.nodes["reply_only"];
  const push = origin.place!.nodes["push"];
  mine.nodes.find((n) => n.id === reply)!.label = "Just reply";
  await api.call("PUT", `/projects/${project.id}/workflow`, mine);

  // Version 2 renames Push and the reply button.
  const v2 = structuredClone(prFlow);
  v2.nodes.find((n) => n.id === "push")!.label = "Push it";
  v2.nodes.find((n) => n.id === "reply_only")!.label = "Reply";
  await api.call("PUT", `/team-library/${block.id}`, { workflow: v2, first: "pull_request", last: "pull_request" });

  await page.reload();
  const banner = page.getByRole("region", { name: "Library updates" });
  await expect(banner).toContainText(`${blockName} changed (v1 → v2): 2 steps changed.`);
  await shot("team-team-library-update");
  await banner.getByRole("button", { name: "Update" }).click();
  await expect(banner).toBeHidden();
  // Both changed the reply button: this project's stays, and it's marked.
  const check = page.getByRole("region", { name: "Things to check" });
  await expect(check).toContainText(`1 thing to check after updating ${blockName} to v2`);
  await expect(check).toContainText("changed this node too; your version is kept");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const updated = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  expect(updated.nodes.find((n) => n.id === push)!.label).toBe("Push it");
  expect(updated.nodes.find((n) => n.id === reply)!.label).toBe("Just reply");
  expect(updated.origins!.find((o) => o.id === block.id)!.version).toBe(2);

  // Someone else may use the entries, not remove them.
  const username = `tl-${suffix}`.slice(0, 30);
  const password = "carols-password-1";
  await api.call("POST", "/users", { username, password });
  const other = await browser.newContext({ baseURL: e2eEnv("URL") });
  expect((await other.request.post("/api/auth/login", { data: { username, password } })).ok()).toBe(true);
  const csrf = text(fields(await (await other.request.get("/api/auth/me")).json())?.csrf_token) ?? "";
  // SAFETY: the team library's list, as the server's bindings type it.
  const theirs = (await (await other.request.get("/api/team-library")).json()) as Entry[];
  expect(theirs.find((e) => e.id === block.id)!.can_edit).toBe(false);
  const denied = await other.request.delete(`/api/team-library/${block.id}`, { headers: { "x-csrf-token": csrf } });
  expect(denied.status()).toBe(403);
  await other.close();

  await api.call("DELETE", `/team-library/${block.id}`);
  await api.call("DELETE", `/team-library/${template.id}`);
});

test("one of your own templates, shared with everyone", async ({ page, api }) => {
  const name = `Shared later ${process.pid}-${test.info().project.name}`;
  await api.call("POST", "/templates", { kind: "workflow", name, workflow: await api.compose<Wf>("plan", "review") });

  await page.goto("/marketplace/workflows");
  const card = page.getByRole("region", { name: "Your library" }).getByRole("listitem", { name });
  await expect(card).not.toContainText("v1");
  await card.getByRole("button", { name: "Share…" }).click();
  const share = card.getByRole("form", { name: `Share ${name}` });
  await expect(share.getByLabel("Shared with")).toHaveText("Everyone on the server");
  await share.getByRole("button", { name: "Share", exact: true }).click();
  // It left Your library for Shared with you, with its version and who added it.
  await expect(card).toHaveCount(0);
  const shared = page.getByRole("region", { name: "Shared with you" }).getByRole("listitem", { name });
  await expect(shared).toContainText("v1");
  await expect(shared).toContainText("by");

  const entry = (await api.call<Entry[]>("GET", "/team-library")).find((e) => e.name === name)!;
  await api.call("DELETE", `/team-library/${entry.id}`);
});
