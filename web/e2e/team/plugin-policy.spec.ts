import { choose, expect, test } from "../fixtures";
import type { PluginPolicy } from "../../src/gen/PluginPolicy";
import { packViews } from "../package";

// The plugin policy and what plugins did:
// the admin keeps plugins from changing tasks and restricts the project; a
// plugin allowed to is cut to the policy; the audit shows it.

test("the plugin policy cuts what a plugin is allowed, and the audit shows it", async ({ page, project, api, shot }) => {
  const before = await api.call<PluginPolicy>("GET", "/plugin-policy");
  const id = `writer-${process.pid}-${test.info().project.name}`;
  const name = `Writer ${test.info().project.name}`;

  // The policy is the server's: one viewport changes it, the other only looks.
  if (test.info().project.name === "phone") {
    await page.goto("/settings/plugins");
    await page.getByRole("link", { name: "Policy" }).click();
    await expect(page.getByRole("button", { name: "Save the policy" })).toBeVisible();
    await expect(page.getByRole("checkbox", { name: /Only these plugins/ })).not.toBeChecked();
    await shot("plugin-policy");
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
    await page.goto("/settings/plugins/audit");
    await expect(page.getByRole("link", { name: "Export CSV" })).toBeVisible();
    await shot("plugin-audit");
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);

    return;
  }

  try {
    await page.goto("/settings/plugins");
    await page.getByRole("link", { name: "Policy" }).click();
    await expect(page.getByRole("heading", { name: "Plugin policy" })).toBeVisible();
    await choose(page.getByLabel("Change tasks: for everyone"), "No");
    await page.getByRole("checkbox", { name: project.name }).check();
    // Catalogs and updates: the organisation's catalogs, approving each update, pinning.
    await expect(page.getByRole("textbox", { name: "The catalog's address" })).toBeVisible();
    await expect(page.getByRole("checkbox", { name: "An admin approves each update" })).not.toBeChecked();
    await expect(page.getByRole("checkbox", { name: "Pin Knowledge" })).not.toBeChecked();
    await shot("plugin-policy");
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
    await expect(page.getByRole("checkbox", { name: /Only these plugins/ })).not.toBeChecked();
    await page.getByRole("button", { name: "Save the policy" }).click();
    await expect(page.getByRole("status")).toContainText("Saved.");

    // A plugin asking to change tasks keeps only reading them.
    await page.goto("/marketplace/all");
    await page.getByLabel("Plugin package").setInputFiles({ name: "writer.stithy", mimeType: "application/octet-stream", buffer: packViews(`id = "${id}"\nname = "${name}"\nversion = "1"\n\n[[views]]\nid = "w"\nname = "${name}"\nplace = "board"\n\n[permissions]\napi = ["tasks.read", "tasks.write"]\n`, { "index.html": "<!doctype html>" }) });
    await page.getByRole("dialog", { name: `Allow ${name}?` }).getByRole("button", { name: "Allow and turn on" }).click();
    const row = page.getByRole("region", { name: "What it may do" });
    await expect(row).toContainText("Read the project's tasks");
    await expect(row).not.toContainText("change tasks");

    // The audit: the policy changed, the plugin added and allowed.
    await page.goto("/settings/plugins");
    await page.getByRole("link", { name: "What plugins did" }).click();
    await choose(page.getByLabel("What", { exact: true }), "Changes to the policy");
    const lines = page.getByRole("list", { name: "What plugins did" });
    await expect(lines.getByRole("listitem").first()).toContainText("Change tasks, for everyone: no; restricted: " + project.name);
    await choose(page.getByLabel("What", { exact: true }), "Grants");
    await expect(lines.getByRole("listitem").filter({ hasText: name }).filter({ hasText: "Allowed it:" })).toContainText("Allowed it: tasks.read");
    await expect(lines.getByRole("listitem").filter({ hasText: name }).filter({ hasText: "Allowed it:" })).not.toContainText("tasks.write");
    await shot("plugin-audit");
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
  } finally {
    await api.call("PUT", "/plugin-policy", before);
    await api.call("DELETE", `/plugins/${id}`).catch(() => undefined);
  }
});
