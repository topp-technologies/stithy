import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { packViews } from "./package";
import { makeRepo } from "./repos";

// The example in examples/plugins/pulse, as a person would install it.
const here = dirname(fileURLToPath(import.meta.url));
const EXAMPLE = join(here, "../../examples/plugins/pulse");

function example(): Buffer {
  const files = Object.fromEntries(readdirSync(join(EXAMPLE, "view")).map((name) => [name, readFileSync(join(EXAMPLE, "view", name), "utf8")]));

  return packViews(readFileSync(join(EXAMPLE, "stithy-plugin.toml"), "utf8"), files);
}

test("the Pulse example: the board as charts, under the board's filters, a task opened from its dot", async ({ browser, page, shot }) => {
  test.setTimeout(90_000);
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `pulse-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    const rooms = await own.api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Pick a room", labels: ["booking"] });
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Pay by card", labels: ["booking"] });
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Rate limits" });
    await own.api.call("POST", `/tasks/${rooms.id}/move`, { state: "done" });

    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "pulse.stithy", mimeType: "application/octet-stream", buffer: example() });
    await p.getByRole("dialog", { name: "Allow Pulse?" }).getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.locator("body")).toContainText("● running");

    await p.goto(`/p/${project.id}/board`);

    if (isPhone(page)) {
      await p.getByRole("combobox", { name: "Board view" }).click();
      await p.getByRole("option", { name: /Pulse/ }).click();
    } else {
      await p.getByRole("button", { name: /Pulse/ }).click();
    }

    const pulse = p.frameLocator('iframe[title="Pulse, a view of Pulse"]');
    const figures = pulse.getByRole("region", { name: "Key figures" });
    await expect(figures).toContainText("2open tasks");
    await expect(figures).toContainText("1done this week");
    await expect(pulse.getByRole("img", { name: /Tasks per column of .*: 2 in Backlog/ })).toBeVisible();
    await expect(pulse.getByRole("img", { name: /made and done per day/ })).toBeVisible();
    await shot("example-pulse", p);

    // The board's search narrows the charts too.
    await p.getByLabel("Search tasks").fill("card");
    await expect(figures).toContainText("1open tasks");
    await p.getByLabel("Search tasks").fill("");
    await expect(figures).toContainText("2open tasks");

    // A task made elsewhere shows up; its dot opens it.
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Send receipts" });
    await expect(figures).toContainText("3open tasks");
    await pulse.getByRole("button", { name: /Send receipts/ }).click();
    await expect(p.getByRole("heading", { name: "Send receipts" }).first()).toBeVisible();
  } finally {
    await own.close();
  }
});
