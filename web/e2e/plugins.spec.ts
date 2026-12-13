import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import type { FlowEdge, FlowNode, PluginInfo } from "../src/gen";
import { expect, isPhone, test, type Api } from "./fixtures";
import { pack } from "./package";

const here = dirname(fileURLToPath(import.meta.url));

/** The test plugin's WebAssembly, built with the daemon (crates/plugin-dist). */
const WASM = join(here, "../../target/plugins/wasm32-wasip2/release/fixture_block.wasm");

/** A `.stithy` package of the test plugin under its own id: a gzipped tar of its manifest and WebAssembly. */
function stithyPackage(id: string, name: string): Buffer {
  const manifest = `id = "${id}"
name = "${name}"
version = "1.0.0"
description = "Says back what it is given."
author = "The tests"

[[kinds]]
id = "echo"
group = "action"
label = "Echo"
schema = { type = "object", properties = { message = { type = "string", title = "Message" } } }

[[kinds]]
id = "trap"
group = "action"
label = "Crash"

[[kinds]]
id = "has_text"
group = "gate"
label = "Has text"
schema = { type = "object", required = ["text"], properties = { text = { type = "string", title = "Text", description = "Refused when it's empty." } } }

[permissions]
storage_kib = 4
http = ["localhost"]
`;

  return pack(manifest, readFileSync(WASM));
}

type Wf = { states: { id: string; name: string }[]; nodes: FlowNode[]; edges: FlowEdge[] };

/** The simple kanban, with a button in its second state that runs the plugin's Crash step. */
async function crashing(api: Api, project: string, plugin: string) {
  const wf = await api.compose<Wf>();
  const doing = wf.states[1]!;
  wf.nodes.push({ id: "crash", state: doing.id, type: "button", label: "Crash it", by: "people", x: 0, y: 400 });
  // A plugin's node: its kind and its settings (the generated types know only Stithy's own).
  wf.nodes.push(JSON.parse(JSON.stringify({ id: "trap", state: doing.id, type: `${plugin}/trap`, x: 300, y: 400 })));
  wf.edges.push({ from: "crash", to: "trap", on: "done" });
  await api.call("PUT", `/projects/${project}/workflow`, wf);

  return wf;
}

test("an admin adds a plugin, allows part of what it asks, sees it stopped after it crashes, and removes it", async ({ page, project, api, shot }, info) => {
  const id = `e2e-${info.project.name.toLowerCase().replace(/[^a-z0-9]/g, "")}-${process.pid}-${info.repeatEachIndex}`;
  const name = `Crashy ${info.project.name}`;

  // Plugins are added and kept in the marketplace.
  await page.goto("/settings");
  await page.getByRole("navigation", { name: "Settings pages" }).getByRole("link", { name: /^Marketplace/ }).click();
  await expect(page.getByRole("heading", { name: "All plugins" })).toBeVisible();
  await page.getByLabel("Plugin package").setInputFiles({ name: `${id}.stithy`, mimeType: "application/octet-stream", buffer: stithyPackage(id, name) });

  // It asks for something: what it asks is shown at once, everything ticked.
  const dialog = page.getByRole("dialog", { name: `Allow ${name}?` });
  await expect(dialog.getByText("Step · Echo")).toBeVisible();
  await expect(dialog.getByText("Gate · Has text")).toBeVisible();
  const host = dialog.getByRole("checkbox", { name: /Reach localhost/ });
  await expect(host).toBeChecked();
  await expect(dialog.getByRole("checkbox", { name: /Keep 4 KiB/ })).toBeChecked();
  await shot("plugins-allow");
  // Not the host; only in this project.
  await host.uncheck();
  await dialog.getByRole("radio", { name: "only some" }).check();
  await dialog.getByRole("checkbox", { name: project.name }).check();
  await dialog.getByRole("button", { name: "Allow and turn on" }).click();
  await expect(dialog).toBeHidden();

  // Its page in the marketplace: what it adds and may do, in words.
  await expect(page).toHaveURL(new RegExp(`/marketplace/plugin/file/${id}$`));
  const row = page.locator("body");
  await expect(row).toContainText("● running");
  await expect(row.getByRole("region", { name: "What it adds" })).toContainText("2 steps");
  await expect(row.getByRole("region", { name: "What it adds" })).toContainText("A gate: Has text");
  await expect(row.getByRole("region", { name: "What it may do" })).toContainText("Up to 4 KB");
  await expect(row.getByRole("button", { name: `Used in ${project.name}` })).toBeVisible();
  // Installed lists it on a card, with the rest a click away.
  await page.getByRole("button", { name: "Back" }).click();
  await expect(page).toHaveURL(/\/marketplace\/installed$/);
  const card = page.getByRole("listitem").filter({ has: page.getByRole("link", { name, exact: true }) });
  await expect(card).toContainText("2 steps");
  await expect(card).toContainText("A gate: Has text");
  await expect(card).not.toContainText("KiB");
  await card.getByRole("link", { name: `Open ${name}` }).click();
  await expect.poll(async () => (await api.call<PluginInfo[]>("GET", "/plugins")).find((p) => p.manifest.id === id)?.granted).toEqual({ storage_kib: 4, http: [], private_network: false, files: [], programs: [], api: [], database_kib: 0, events: [], webhooks: [], agent_context: false, act_as: [], connections: false, mcp: false, repository: false, steps: false, needs: false, holds: false, mail: false });

  // Its kinds are offered to the editors.
  await expect.poll(async () => (await api.call<{ id: string; plugin?: string }[]>("GET", "/flow-kinds")).filter((k) => k.plugin === id).map((k) => k.id)).toEqual([`${id}/echo`, `${id}/trap`, `${id}/has_text`]);

  // A step of it that crashes three times: it's stopped.
  const wf = await crashing(api, project.id, id);
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Crash the plugin" });
  await api.call("POST", `/tasks/${task.id}/move`, { state: wf.states[1]!.id });

  for (let i = 0; i < 3; i++) await api.call("POST", `/tasks/${task.id}/buttons/crash`, {}).catch(() => null);
  await page.reload();
  await expect(row).toContainText("● stopped");
  await expect(row.getByRole("alert")).toContainText("Stopped after failing 3 times in 10 minutes; last: the plugin crashed (wasm trap");
  await shot("plugins-stopped");

  // Its log says why; turning it on again restarts it.
  await row.getByRole("button", { name: "Show the log" }).click();
  const log = page.getByRole("dialog", { name: `${name} · log` });
  await expect(log.getByRole("list", { name: "Log" })).toContainText("failure");
  await log.getByRole("button", { name: "Failures" }).click();
  await expect(log.getByRole("list", { name: "Log" }).getByRole("listitem").first()).toContainText("failure");
  await log.getByRole("button", { name: "Turn on" }).click();
  await log.getByRole("button", { name: "Close" }).click();
  await expect(row).toContainText("● running");

  // Turned off, then removed from its menu.
  await row.getByRole("button", { name: "Turn off" }).click();
  await expect(row).toContainText("● off");
  await row.getByRole("button", { name: `More for ${name}` }).click();
  await page.getByRole("menuitem", { name: "Remove…" }).click();
  await page.getByRole("dialog", { name: `Remove ${name}?` }).getByRole("button", { name: "Remove" }).click();
  await expect(page).toHaveURL(/\/marketplace\/installed$/);
  await expect(page.getByRole("link", { name, exact: true })).toHaveCount(0);
  expect((await api.call<PluginInfo[]>("GET", "/plugins")).some((p) => p.manifest.id === id)).toBe(false);

  // On a phone too, adding the next one is a scroll away (the harnesses are above).
});


/** Adds the test plugin through the API, allowed its storage, for every project. */
async function installed(api: Api, id: string, name: string) {
  await api.call("POST", "/plugins", stithyPackage(id, name));
  await api.call("PUT", `/plugins/${id}/grant`, { storage_kib: 4, private_network: false });
}

test("a plugin's gate in the workflow editor and its step in an automation", async ({ page, project, api, shot }, info) => {
  const id = `e2e-ed-${info.project.name.toLowerCase().replace(/[^a-z0-9]/g, "")}-${process.pid}-${info.repeatEachIndex}`;
  const name = `Echo ${info.project.name} editors`;
  await installed(api, id, name);

  try {
    // The workflow: the third state's gates offer the plugin's, tagged with where it comes from.
    const wf = await api.compose<Wf>();
    await api.call("PUT", `/projects/${project.id}/workflow`, wf);
    const review = wf.states[2]!;
    await page.goto(`/p/${project.id}/workflow`);
    const add = page.getByRole("button", { name: `Add a trigger to ${review.name}` });
    await add.scrollIntoViewIfNeeded();
    await add.click();
    const menu = page.getByRole("menu");
    const item = menu.getByRole("menuitem", { name: new RegExp(`^Has text from ${name}`) });
    await item.scrollIntoViewIfNeeded();
    await expect(item).toBeVisible();
    await shot("plugins-add-menu");
    await item.click();

    // Its settings from the kind's schema.
    const inspector = page.getByRole("complementary", { name: "Settings" });
    await expect(inspector).toContainText(`From the plugin ${name}`);
    await inspector.getByLabel("Text *").fill("{{doc.summary}}");
    await shot("plugins-inspector");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect
      .poll(async () => (await api.call<Wf>("GET", `/projects/${project.id}/workflow`)).nodes.filter((n) => n.type === `${id}/has_text`).map((n) => JSON.parse(JSON.stringify(n)).text))
      .toEqual(["{{doc.summary}}"]);

    // It refuses a task without a summary.
    const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Book rooms by the hour" });
    await api.call("POST", `/tasks/${task.id}/move`, { state: wf.states[1]!.id });
    const answer = await api.call("POST", `/tasks/${task.id}/move`, { state: review.id }).catch((e: Error) => e.message);
    expect(answer).toContain(": 409 ");
    expect(answer).toContain("the text is empty");

    // An automation: a webhook, then the plugin's Echo, which a run carries out.
    await page.goto(`/p/${project.id}/views/automations/automations?at=new`);
    const ui = page.frameLocator('iframe[title="Automations, a view of Automations"]');
    await ui.locator("#automation-name").fill("Say hello");
    await ui.getByRole("button", { name: "Add a trigger" }).click();
    await ui.getByRole("menuitem", { name: /^A webhook/ }).click();
    await ui.getByRole("button", { name: "Add a step", exact: true }).click();
    await ui.getByRole("menuitem", { name: new RegExp(`^Echo.*from ${name}`) }).click();
    const panel = ui.getByRole("complementary", { name: "Settings" });
    await expect(panel.getByLabel("Type", { exact: true })).toHaveText(new RegExp(`Echo \\(from ${name}\\)`));
    await expect(panel).toContainText(`From the plugin ${name}`);
    await panel.getByLabel("Message").fill("Hello {{project.name}}");
    await panel.getByRole("button", { name: "Close" }).click();
    await expect(ui.locator(isPhone(page) ? "body" : ".react-flow__node").getByText(/Hello/).first()).toBeVisible();
    await ui.getByRole("button", { name: "Create", exact: true }).click();
    // (Once: the other device's test may have let it already.)
    await page
      .getByRole("dialog", { name: "Let Automations act as you?" })
      .getByRole("button", { name: "Let it" })
      .click({ timeout: 3000 })
      .catch(() => null);
    await expect(page).not.toHaveURL(/at=new/);

    await page.goto(`/p/${project.id}/views/automations/automations`);
    const card = ui.getByRole("listitem", { name: "Say hello" });
    await card.getByRole("button", { name: "Run now" }).click();
    // A webhook's run asks for a sample body first: none.
    await ui.getByRole("dialog", { name: "Run Say hello" }).getByRole("button", { name: "Run", exact: true }).click();
    await expect(card.getByRole("button", { name: /Last run/ })).toContainText("Done", { timeout: 15_000 });
  } finally {
    await api.call("DELETE", `/plugins/${id}`);
  }
});
