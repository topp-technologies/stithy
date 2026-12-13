import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { choose, expect, installedCard, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { pack } from "./package";
import { makeRepo } from "./repos";

const here = dirname(fileURLToPath(import.meta.url));

/** The test tool plugin: `echo` answers its text, `fail` an error. */
const TOOLS = join(here, "../../target/plugins/wasm32-wasip2/release/fixture_tool.wasm");

const MANIFEST = `id = "deploy-desk"
name = "Deploy desk"
version = "1.0.0"
description = "Deploys to staging."
author = "The tests"

[[tools]]
name = "echo"
description = "Says back what it is given."
input = { type = "object", properties = { text = { type = "string" } } }

[[tools]]
name = "fail"
description = "Always says no."

[permissions]
http = ["localhost"]
storage_kib = 4
`;

interface LibraryItem {
  name: string;
  leave_out?: string[];
}

// Installing a plugin changes every project's agents, so on a daemon of the test's own.
test("a tool plugin's tools are listed, and a library agent and a step leave some out", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `agent-tools-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });

    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "deploy-desk.stithy", mimeType: "application/octet-stream", buffer: pack(MANIFEST, readFileSync(TOOLS)) });
    const allow = p.getByRole("dialog", { name: "Allow Deploy desk?" });
    await expect(allow).toContainText("Agents in the projects you pick can call its 2 tools: deploy_desk_echo, deploy_desk_fail.");
    await allow.getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.locator("body")).toContainText("● running");
    await expect(p.getByRole("region", { name: "What it adds" })).toContainText("2 tools for agents");
    await expect(p.getByRole("button", { name: /Used in every project/ })).toBeVisible();
    // What agents are told of each tool, for developers.
    await p.getByText("For developers").click();
    await expect(p.getByRole("list", { name: "Tools it gives agents" })).toContainText("deploy_desk_echo");
    await p.goto("/marketplace/installed");
    const tools = installedCard(p, "Deploy desk");
    await expect(tools).toContainText("2 tools for agents");
    await tools.scrollIntoViewIfNeeded();
    await shot("plugins-tools", p);

    // A library agent: every tool ticked until one is unticked.
    await p.goto("/settings/agents");
    await p.getByRole("button", { name: "New agent", exact: true }).click();
    const dialog = p.getByRole("dialog", { name: "New agent" });
    await dialog.getByLabel("Name", { exact: true }).fill("captain");
    const picker = dialog.getByRole("group", { name: "Tools from plugins" });
    await expect(picker).toContainText("2 of 2");
    const group = picker.getByRole("group", { name: "Deploy desk" });
    await group.getByRole("button", { name: "Show 2 tools" }).click();
    await group.getByRole("checkbox", { name: /deploy_desk_fail/ }).uncheck();
    await expect(picker).toContainText("1 of 2");
    await expect(group.getByRole("checkbox", { name: "Deploy desk: all its tools" })).toHaveJSProperty("indeterminate", true);
    await shot("library-agent-tools", p);
    await dialog.getByRole("button", { name: "Add agent" }).click();
    await expect(dialog).toBeHidden();
    const items = await own.api.call<LibraryItem[]>("GET", "/library");
    expect(items.find((i) => i.name === "captain")?.leave_out).toEqual(["deploy_desk_fail"]);

    // Unticking the plugin leaves out all of its tools, those added later too.
    await p.getByRole("button", { name: "Edit captain" }).click();
    const edit = p.getByRole("dialog", { name: /Edit agent/ });
    const all = edit.getByRole("checkbox", { name: "Deploy desk: all its tools" });
    await all.uncheck();
    await edit.getByRole("button", { name: "Save" }).click();
    await expect(edit).toBeHidden();
    expect((await own.api.call<LibraryItem[]>("GET", "/library")).find((i) => i.name === "captain")?.leave_out).toEqual(["deploy-desk"]);
    await p.getByRole("button", { name: "Edit captain" }).click();
    await expect(edit.getByRole("group", { name: "Tools from plugins" })).toContainText("all left out");
    await all.check();
    await edit.getByRole("group", { name: "Deploy desk" }).getByRole("button", { name: "Show 2 tools" }).click();
    await edit.getByRole("checkbox", { name: /deploy_desk_fail/ }).uncheck();
    await edit.getByRole("button", { name: "Save" }).click();
    await expect(edit).toBeHidden();
    expect((await own.api.call<LibraryItem[]>("GET", "/library")).find((i) => i.name === "captain")?.leave_out).toEqual(["deploy_desk_fail"]);

    // A step: what its agent leaves out shows, and it leaves out more.
    if (isPhone(page)) return;
    await p.goto(`/p/${project.id}/workflow`);
    await p.getByRole("button", { name: "Add a trigger to Backlog" }).click();
    await p.getByRole("menu").getByRole("menuitem", { name: "Button" }).click();
    const inspector = p.getByRole("complementary", { name: "Settings" });
    await p.keyboard.type("Ship");
    await inspector.getByRole("button", { name: "Add where it goes on to: then" }).click();
    await p.getByRole("menu").getByRole("menuitem", { name: "Start an agent" }).click();
    await choose(inspector.getByLabel("Agent", { exact: true }), /^captain/);
    const stepTools = inspector.getByRole("group", { name: "Tools from plugins" });
    await expect(stepTools).toContainText("As captain gets them");
    // Knowledge's tools are there too (it comes with Stithy): Deploy desk's are counted on their own.
    const stepDesk = stepTools.getByRole("group", { name: "Deploy desk" });
    await expect(stepDesk).toContainText("1 of 1");
    await stepDesk.getByRole("button", { name: "Show 2 tools" }).click();
    await expect(stepDesk.getByRole("checkbox", { name: /deploy_desk_fail/ })).toBeDisabled();
    await expect(stepDesk).toContainText("left out by the agent");
    await stepDesk.getByRole("checkbox", { name: /deploy_desk_echo/ }).uncheck();
    await expect(stepDesk).toContainText("all left out");
    await shot("step-agent-tools", p);
  } finally {
    await own.close();
  }
});
