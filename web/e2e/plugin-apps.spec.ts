import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, installedCard, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { packFiles } from "./package";
import { makeRepo } from "./repos";

const here = dirname(fileURLToPath(import.meta.url));
const WASM = join(here, "../../target/plugins/wasm32-wasip2/release/fixture_app.wasm");

const MANIFEST = `id = "jot"
name = "Jot"
version = "1.0.0"
description = "Notes of its own."
app = true
sql = true

[[tables]]
name = "notes"
columns = { title = "text", body = "text" }
search = ["title", "body"]

[[views]]
id = "home"
name = "Jot notes"
place = "home"

[[views]]
id = "setup"
name = "Jot"
place = "project_settings"

[permissions]
storage_kib = 4
database_kib = 2048
events = ["task.created", "session.ended"]
webhooks = ["inbox"]
agent_context = true
act_as = ["tasks.read", "tasks.write"]
connections = true
mcp = true
mail = true
`;

const ITEMS = "CREATE TABLE items (id TEXT PRIMARY KEY, n BIGINT);";

// No stylesheet or SDK of its own: Stithy adds both.
const PAGE = `<!doctype html><html><head><title>Jot</title></head><body><p id="where">…</p><stithy-markdown id="md"></stithy-markdown><button id="let">Let Jot work for me</button><p id="out"></p><script src="/plugin-sdk/components.js"></script><script src="app.js"></script></body></html>`;

const APP = `(async () => {
const stithy = await Stithy.connect();
document.getElementById("where").textContent = stithy.project ? "In a project" : "Outside projects";
document.getElementById("md").text = "**Bold** note";
document.getElementById("let").onclick = async () => {
  const scopes = await stithy.delegate(["tasks.read", "tasks.write"]);
  document.getElementById("out").textContent = "May: " + scopes.join(", ");
};
})();
`;

// Installing a plugin changes the whole server, so on a daemon of the test's own.
test("a long-lived plugin: what it asks, its own section, and people letting it act as them", async ({ browser, page, shot }) => {
  test.setTimeout(90_000);
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({
      name: "jot.stithy",
      mimeType: "application/octet-stream",
      buffer: packFiles(MANIFEST, readFileSync(WASM), { "migrations/sqlite/0001_items.sql": ITEMS, "migrations/postgres/0001_items.sql": ITEMS, "view/index.html": PAGE, "view/app.js": APP }),
    });
    const allow = p.getByRole("dialog", { name: "Allow Jot?" });
    await expect(allow.getByRole("checkbox", { name: /Keep 2048 KiB in the database/ })).toBeChecked();
    await expect(allow).toContainText("which it may also query with SQL");
    await expect(allow.getByRole("checkbox", { name: /Hear of tasks made/ })).toBeChecked();
    await expect(allow.getByRole("checkbox", { name: /Hear of agents that ended/ })).toBeChecked();
    await expect(allow.getByRole("checkbox", { name: /Take requests at inbox/ })).toBeChecked();
    await expect(allow.getByRole("checkbox", { name: /Add to what agents start with/ })).toBeChecked();
    await expect(allow.getByRole("checkbox", { name: /let it read the project's tasks as them/ })).toBeChecked();
    // Not told of agents, and it may never change tasks as anyone.
    await allow.getByRole("checkbox", { name: /Hear of agents that ended/ }).uncheck();
    await allow.getByRole("checkbox", { name: /let it change tasks as them/ }).uncheck();
    await shot("plugin-apps-allow", p);
    await allow.getByRole("button", { name: "Allow and turn on" }).click();
    await expect(allow).toBeHidden();

    await expect(p.locator("body")).toContainText("● running");
    const may = p.getByRole("region", { name: "What it may do" });
    await expect(may).toContainText("up to 2 MB in Stithy's database");
    await expect(may).toContainText("Tasks made");
    await expect(may).not.toContainText("agents that ended");
    await p.goto("/marketplace/installed");
    await expect(installedCard(p, "Jot")).toBeVisible();

    // Each person decides what it may do as them: only what it was allowed to ask.
    await p.goto("/account");
    // (Automations, which comes with Stithy, is there too.)
    const acting = p.getByTestId("acting-as-you").getByRole("group", { name: "Jot" });
    await expect(acting).toContainText("Jot");
    const read = acting.getByRole("checkbox", { name: "Read the project's tasks" });
    await expect(read).not.toBeChecked();
    await expect(acting.getByRole("checkbox", { name: "Change tasks" })).toHaveCount(0);
    await read.check();
    await expect(read).toBeChecked();
    await shot("plugin-apps-account", p);
    await expect.poll(async () => (await own.api.call<{ plugin: string; scopes: string[] }[]>("GET", "/plugin-delegations")).find((d) => d.plugin === "jot")?.scopes).toEqual(["tasks.read"]);

    // Taken back by unticking it.
    await read.uncheck();
    await expect.poll(async () => (await own.api.call<{ plugin: string; scopes: string[] }[]>("GET", "/plugin-delegations")).find((d) => d.plugin === "jot")?.scopes).toEqual([]);

    // Its page outside projects, from the account menu: themed by Stithy, with its components.
    if (isPhone(page)) {
      await p.getByRole("button", { name: "More", exact: true }).click();
      await p.getByRole("dialog", { name: "More" }).getByRole("link", { name: "Jot notes" }).click();
    } else {
      await p.getByRole("button", { name: /^Account menu for/ }).click();
      await p.getByRole("menu", { name: "Account" }).getByRole("menuitem", { name: "Jot notes" }).click();
    }

    const home = p.frameLocator('iframe[title="Jot notes, a view of Jot"]');
    await expect(home.getByText("Outside projects")).toBeVisible();
    await expect(home.locator("strong", { hasText: "Bold" })).toBeVisible();
    await expect.poll(() => home.locator("body").evaluate((b) => getComputedStyle(b).backgroundColor)).toBe("rgb(20, 18, 15)");

    // It asks to act as the person: Stithy asks, for only what it may ask.
    await home.getByRole("button", { name: "Let Jot work for me" }).click();
    const asked = p.getByRole("dialog", { name: "Let Jot act as you?" });
    await expect(asked).toContainText("read the project's tasks");
    await expect(asked).not.toContainText("change tasks");
    await shot("plugin-apps-delegate", p);
    await asked.getByRole("button", { name: "Let it" }).click();
    await expect(home.getByText("May: tasks.read")).toBeVisible();

    // A section of a project's settings.
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `plugin-apps-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    await p.goto(`/p/${project.id}/settings`);
    await expect(p.getByRole("heading", { name: "JOT" })).toBeVisible();
    await expect(p.frameLocator('iframe[title="Jot, a view of Jot"]').getByText("In a project")).toBeVisible();
  } finally {
    await own.close();
  }
});
