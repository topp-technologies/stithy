import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { choose, expect, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { packViews } from "./package";
import { makeRepo } from "./repos";

const MANIFEST = `id = "lanes"
name = "Lanes"
version = "1.2.0"
description = "Tasks in lanes."
author = "The tests"

[[views]]
id = "lanes"
name = "Lanes"
place = "board"

[[views]]
id = "notes"
name = "Notes"
place = "task"

[[views]]
id = "quiet"
name = "Quiet"
place = "page"
entry = "quiet.html"

[permissions]
api = ["tasks.read", "tasks.write", "agents.start"]
`;

/** A view that lists the tasks, names the task it is shown with, and tries to make one. */
const APP = `let next = 0;
let onTask = false;
let project = "";
let query = "";
const waiting = new Map();
const call = (name, fields = {}) =>
  new Promise((ok, no) => {
    next += 1;
    waiting.set(next, { ok, no });
    parent.postMessage({ stithy: 1, id: next, call: name, ...fields }, "*");
  });
const api = (method, path, body) => call("api", { method, path, body });
addEventListener("message", (e) => {
  if (e.data?.event?.type === "filters") query = e.data.event.filters.query.toLowerCase();
  if (e.data?.event) return !onTask && show();
  const w = waiting.get(e.data?.id);
  if (!w) return;
  waiting.delete(e.data.id);
  e.data.error ? w.no(e.data.error) : w.ok(e.data.result);
});
const out = document.getElementById("out");
async function show() {
  const board = await api("GET", "/projects/" + project + "/board");
  out.textContent = "Tasks: " + board.tasks.map((t) => t.title).filter((t) => t.toLowerCase().includes(query)).sort().join(", ");
}
(async () => {
  const hello = await call("hello");
  project = hello.project;
  query = hello.filters?.query.toLowerCase() ?? "";
  document.body.style.background = hello.theme.bg;
  document.body.style.color = hello.theme.fg;
  document.getElementById("where").textContent = "Shown on the " + hello.place;
  if (hello.task) {
    onTask = true;
    const task = await api("GET", "/tasks/" + hello.task);
    out.textContent = "With " + task.title;
  } else {
    await call("subscribe");
    await show();
  }
})();
document.getElementById("make").onclick = () => api("POST", "/projects/" + project + "/tasks", { title: "From Lanes" }).then(show, (e) => (out.textContent = "Refused: " + e.message));
`;

const INDEX = `<!doctype html><meta charset="utf-8"><title>Lanes</title><p id="where"></p><p id="out">…</p><button id="make">Make a task</button><script src="app.js"></script>`;

// Installing a plugin changes every project's board, so on a daemon of the test's own.
test("a plugin's views: allowed to read only, on the board, as a task's tab, and a page that doesn't load", async ({ browser, page, shot }) => {
  test.setTimeout(90_000);
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `plugin-views-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    const task = await own.api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Rate limits per address" });

    // Allowed to read the tasks, not to change them or start agents.
    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "lanes.stithy", mimeType: "application/octet-stream", buffer: packViews(MANIFEST, { "index.html": INDEX, "app.js": APP, "quiet.html": "<!doctype html><title>Quiet</title><p>Not a word.</p>" }) });
    const allow = p.getByRole("dialog", { name: "Allow Lanes?" });
    await expect(allow).toContainText("Board view · Lanes");
    await expect(allow).toContainText("Task tab · Notes");
    await expect(allow).toContainText("they can't read the page, your session or other sites");
    await expect(allow.getByRole("checkbox", { name: /Read the project's tasks/ })).toBeChecked();
    await allow.getByRole("checkbox", { name: /Change tasks/ }).uncheck();
    await allow.getByRole("checkbox", { name: /Start agents/ }).uncheck();
    await shot("plugin-views-allow", p);
    await allow.getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.getByRole("region", { name: "What it may do" })).toContainText("Read the project's tasks");
    await expect(p.getByRole("region", { name: "What it adds" })).toContainText("A board view: Lanes");

    // On the board: a view beside Whose turn and Table.
    await p.goto(`/p/${project.id}/board`);

    if (isPhone(page)) await choose(p.getByRole("combobox", { name: "Board view" }), "Lanes · plugin");
    else await p.getByRole("group", { name: "Board view" }).getByRole("button", { name: /Lanes/ }).click();

    // It shows as Stithy's own; the puzzle piece says whose it is and what it may do.
    await p.getByRole("button", { name: "About the plugin Lanes" }).click();
    const about = p.getByRole("dialog", { name: "About the plugin Lanes" });
    await expect(about).toContainText("1.2.0 · by The tests");
    await expect(about).toContainText("It reads tasks as you.");
    await p.keyboard.press("Escape");
    await expect(about).toBeHidden();
    const lanes = p.frameLocator('iframe[title="Lanes, a view of Lanes"]');
    await expect(lanes.getByText("Shown on the board")).toBeVisible();
    await expect(lanes.getByText("Tasks: Rate limits per address")).toBeVisible();
    await shot("plugin-views-board", p);

    // Changing a task wasn't allowed: the view is told, and so is the person.
    await lanes.getByRole("button", { name: "Make a task" }).click();
    await expect(lanes.getByText("Refused: Lanes wasn't allowed to change tasks")).toBeVisible();
    await expect(p.getByRole("status").filter({ hasText: "Lanes wasn't allowed to change tasks" })).toBeVisible();

    // It hears what happens: a task made elsewhere shows.
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Backups to S3" });
    await expect(lanes.getByText("Tasks: Backups to S3, Rate limits per address")).toBeVisible();
    // Under the board's filters, like Whose turn and Table.
    await p.getByLabel("Search tasks").fill("backups");
    await expect(lanes.getByText("Tasks: Backups to S3", { exact: true })).toBeVisible();
    await p.getByLabel("Search tasks").fill("");
    await expect(lanes.getByText("Tasks: Backups to S3, Rate limits per address")).toBeVisible();

    // Kept: the board opens on it again.
    await p.reload();
    await expect(lanes.getByText("Tasks: Backups to S3, Rate limits per address")).toBeVisible();

    // A task's tab, with whose it is beside the tabs.
    await p.goto(`/p/${project.id}/tasks/${task.id}`);
    await p.getByRole("tab", { name: "Notes" }).click();
    await expect(p.getByRole("button", { name: "About the plugin Lanes" })).toBeVisible();
    await expect(p.frameLocator('iframe[title="Notes, a view of Lanes"]').getByText("With Rate limits per address")).toBeVisible();
    await shot("plugin-views-task", p);

    // A page in the project's apps; it says nothing, so it shows it didn't load.
    if (isPhone(page)) {
      await p.getByRole("button", { name: "More" }).click();
      await p.getByRole("dialog", { name: "More" }).getByRole("link", { name: "Quiet" }).click();
    } else {
      await p.getByRole("link", { name: "Quiet" }).click();
    }

    await expect(p.getByRole("button", { name: "About the plugin Lanes" })).toBeVisible();
    const failed = p.getByRole("alert").filter({ hasText: "Lanes's Quiet didn't load" });
    await expect(failed).toBeVisible({ timeout: 15_000 });
    await shot("plugin-views-quiet", p);
    await failed.getByRole("button", { name: "Back to the board" }).click();
    await expect(p).toHaveURL(new RegExp(`/p/${project.id}/board`));
  } finally {
    await own.close();
  }
});

const here = dirname(fileURLToPath(import.meta.url));
const HANDLER = join(here, "../../target/plugins/wasm32-wasip2/release/fixture_view.wasm");

// Written with Stithy's SDK, as a view would be.
const FORECAST = `<!doctype html><title>Forecast</title><link rel="stylesheet" href="/plugin-sdk/stithy.css"><button id="ask" class="stithy-primary">Ask</button> <button id="fail">Fail</button><p id="out">…</p><script src="/plugin-sdk/stithy.js"></script><script src="forecast.js"></script>`;

const FORECAST_JS = `const out = document.getElementById("out");
Stithy.connect().then((stithy) => {
  out.textContent = "Ready in " + stithy.place;
  document.getElementById("ask").onclick = async () => {
    const echo = await stithy.plugin("echo", { city: "Kiel" });
    const n = await stithy.plugin("count");
    const where = await stithy.plugin("where");
    const board = await stithy.plugin("board");
    out.textContent = echo.city + " for " + where.viewer.username + ", call " + n + ", " + board.tasks + " tasks";
  };
  document.getElementById("fail").onclick = () => stithy.plugin("fail").catch((e) => (out.textContent = "Failed: " + e.message + " (" + e.code + ")"));
});
`;

// Its settings page: no project, its WebAssembly with the same storage.
const SETUP = `<!doctype html><title>Setup</title><link rel="stylesheet" href="/plugin-sdk/stithy.css"><p id="out">…</p><script src="/plugin-sdk/stithy.js"></script><script src="setup.js"></script>`;

const SETUP_JS = `Stithy.connect().then(async (stithy) => {
  const n = await stithy.plugin("count");
  const reach = await stithy.get("/plugins").then(() => "reached", (e) => e.message);
  document.getElementById("out").textContent = "Setup, no project: " + (stithy.project === null) + ", call " + n + ", " + reach;
});
`;

test("a plugin's view asks its own WebAssembly", async ({ browser, page }) => {
  test.setTimeout(90_000);
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `plugin-handler-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    const manifest = `id = "weather"\nname = "Weather"\nversion = "1.0.0"\n\n[[views]]\nid = "forecast"\nname = "Forecast"\nplace = "page"\n\n[[views]]\nid = "setup"\nname = "Weather setup"\nplace = "settings"\nentry = "setup.html"\n\n[permissions]\nstorage_kib = 4\napi = ["tasks.read"]\n`;

    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "weather.stithy", mimeType: "application/octet-stream", buffer: packViews(manifest, { "index.html": FORECAST, "forecast.js": FORECAST_JS, "setup.html": SETUP, "setup.js": SETUP_JS }, readFileSync(HANDLER)) });
    await p.getByRole("dialog", { name: "Allow Weather?" }).getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.locator("body")).toContainText("● running");

    await p.goto(`/p/${project.id}/views/weather/forecast`);
    const forecast = p.frameLocator('iframe[title="Forecast, a view of Weather"]');
    await expect(forecast.getByText("Ready in page")).toBeVisible();
    await forecast.getByRole("button", { name: "Ask" }).click();
    await expect(forecast.getByText("Kiel for owner, call 1, 0 tasks")).toBeVisible();
    await forecast.getByRole("button", { name: "Ask" }).click();
    await expect(forecast.getByText("Kiel for owner, call 2, 0 tasks")).toBeVisible();
    await forecast.getByRole("button", { name: "Fail" }).click();
    await expect(forecast.getByText("Failed: the forecast service said no (plugin)")).toBeVisible();

    // Its settings page, from its own page.
    await p.goto("/marketplace/plugin/file/weather");
    await p.getByRole("link", { name: "Weather setup" }).click();
    const setup = p.frameLocator('iframe[title="Weather setup, a view of Weather"]');
    await expect(setup.getByText("Setup, no project: true, call 3, a plugin can't use GET /plugins")).toBeVisible();
    await p.getByRole("button", { name: "Back" }).click();
    await expect(p).toHaveURL(/\/marketplace\/plugin\/[^/]+\/weather$/);
  } finally {
    await own.close();
  }
});
