import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import type { PluginInfo } from "../src/gen";
import { expect, installedCard, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { pack } from "./package";
import { makeRepo } from "./repos";

const here = dirname(fileURLToPath(import.meta.url));

/** The demo agent's WebAssembly, built with the daemon (crates/plugin-dist). */
const DEMO = join(here, "../../target/plugins/wasm32-wasip2/release/harness_demo.wasm");

/** The demo agent as an uploaded harness of another id. */
function otherDemo(): Buffer {
  const manifest = `id = "other-demo"
name = "Other demo"
version = "0.2.0"
description = "The demo agent, uploaded."
author = "The tests"
harness = true

[permissions]
programs = ["stithyd"]
files = ["$XDG_DATA_HOME/stithy/demo", "~/.local/share/stithy/demo"]
`;

  return pack(manifest, readFileSync(DEMO));
}

// Harnesses come and go here, so on a daemon of the test's own.
test("the harnesses that came with Stithy can be removed and installed again, an uploaded one waits to be allowed, and with none agents can't start", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    await p.goto("/marketplace/agents");
    const harnesses = p.getByRole("list", { name: "Coding agents" }).getByRole("listitem");
    // All but the demo agent without a terminal, which the default set leaves out.
    await expect(harnesses.filter({ hasText: "Installed" })).toHaveCount(5);
    // Its page says what it may do in the agents' accounts; where it came from is for developers.
    await p.getByRole("link", { name: "Open Claude Code" }).click();
    await expect(p.getByRole("region", { name: "What it may do" })).toContainText("Run claude · read and write $CLAUDE_CONFIG_DIR, ~/.claude, ~/.claude.json");
    await p.getByText("For developers").click();
    await expect(p.getByText(/^harness-claude [\d.]+ · from Stithy's catalog$/)).toBeVisible();
    await p.goto("/marketplace/agents");
    await shot("harnesses", p);

    // The same harness as one installed is refused.
    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "other-demo.stithy", mimeType: "application/octet-stream", buffer: otherDemo() });
    await expect(p.getByRole("alert").filter({ hasText: "already the harness “demo”" })).toBeVisible();

    // Removed from its menu: Stithy doesn't bring it back.
    await p.goto("/marketplace/installed");
    await installedCard(p, "Demo agent").getByRole("link", { name: "Open Demo agent" }).click();
    await p.getByRole("button", { name: "More for Demo agent" }).click();
    await p.getByRole("menuitem", { name: "Remove…" }).click();
    const removing = p.getByRole("dialog", { name: "Remove Demo agent?" });
    await expect(removing).toContainText("Stithy doesn't install it again");
    // What goes, part by part: no session of it runs, so nothing breaks.
    await expect(removing.getByRole("list", { name: "What removing it does" })).toContainText("GoesCoding agent Demo agentNew sessions can't use it");
    await shot("plugin-remove", p);
    await removing.getByRole("button", { name: "Remove", exact: true }).click();
    await expect(p).toHaveURL(/\/marketplace\/installed$/);
    await expect(installedCard(p, "Demo agent")).toHaveCount(0);
    await expect(installedCard(p, "Claude Code")).toBeVisible();

    // An uploaded harness: what it asks in the accounts, each can be unticked.
    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "other-demo.stithy", mimeType: "application/octet-stream", buffer: otherDemo() });
    const allow = p.getByRole("dialog", { name: "Allow Other demo?" });
    await expect(allow).toContainText("Harness · Other demo");
    await expect(allow).toContainText("A harness works in your agents' accounts");
    await expect(allow.getByRole("checkbox", { name: /Run stithyd/ })).toBeChecked();
    await allow.getByRole("checkbox", { name: /Read and write \$XDG_DATA_HOME\/stithy\/demo/ }).uncheck();
    await shot("harnesses-allow", p);
    await allow.getByRole("button", { name: "Allow and turn on" }).click();
    const other = p.locator("body");
    await expect(other).toContainText("● running");
    await expect(p.getByRole("region", { name: "What it may do" })).toContainText("Run stithyd · read and write ~/.local/share/stithy/demo");
    await p.getByText("For developers").click();
    await expect(other).toContainText("by The tests");
    await own.api.call("DELETE", "/plugins/other-demo");

    // The marketplace offers the removed one again; installing asks what it may do first.
    await p.goto("/marketplace/all");
    await p.getByRole("navigation", { name: "Categories" }).getByRole("link", { name: /Coding agents/ }).click();
    const agents = p.getByRole("list", { name: "Coding agents" }).getByRole("listitem");
    await expect(agents).toHaveCount(6);
    const offered = agents.filter({ hasNotText: "no terminal" }).filter({ hasText: "Demo agent" });
    await expect(offered).toContainText("Official · Stithy");
    await shot("harnesses-add", p);
    await offered.getByRole("button", { name: "Install Demo agent" }).click();
    await p.getByRole("dialog", { name: "Allow Demo agent?" }).getByRole("button", { name: "Install and allow" }).click();
    await expect(offered).toContainText("Installed");
    await offered.getByRole("link", { name: "Open Demo agent" }).click();
    await expect(p.locator("body")).toContainText("● running");

    // With none, the start dialog says where to add one.
    for (const plugin of await own.api.call<PluginInfo[]>("GET", "/plugins")) await own.api.call("DELETE", `/plugins/${plugin.manifest.id}`);
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `no-harness-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    await p.goto(`/p/${project.id}/sessions`);
    await p.getByRole("button", { name: "New session" }).first().click();
    const start = p.getByRole("dialog", { name: "New session" });
    await expect(start.getByRole("alert").filter({ hasText: "No harness is installed" })).toContainText("turn one on under its Installed");
    await expect(start.getByRole("button", { name: "Start session" })).toBeDisabled();
    await shot("harnesses-none", p);
  } finally {
    await own.close();
  }
});
