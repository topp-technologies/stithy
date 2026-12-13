import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { packViews } from "./package";
import { makeRepo } from "./repos";

// The example in examples/plugins/task-map, as a person would install it.
const here = dirname(fileURLToPath(import.meta.url));
const EXAMPLE = join(here, "../../examples/plugins/task-map");

function example(): Buffer {
  const files = Object.fromEntries(readdirSync(join(EXAMPLE, "view")).map((name) => [name, readFileSync(join(EXAMPLE, "view", name), "utf8")]));

  return packViews(readFileSync(join(EXAMPLE, "stithy-plugin.toml"), "utf8"), files);
}

test("the Task map example: tasks and their sub-tasks under the board's filters, opened from the map", async ({ browser, page, shot }) => {
  test.setTimeout(90_000);
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `task-map-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    const booking = await own.api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Booking" });
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Pick a room", parent_id: booking.id });
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Pay by card", parent_id: booking.id });
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Rate limits" });

    await p.goto("/marketplace/all");
    await p.getByLabel("Plugin package").setInputFiles({ name: "task-map.stithy", mimeType: "application/octet-stream", buffer: example() });
    await p.getByRole("dialog", { name: "Allow Task map?" }).getByRole("button", { name: "Allow and turn on" }).click();
    await expect(p.locator("body")).toContainText("● running");

    await p.goto(`/p/${project.id}/board`);

    if (isPhone(page)) {
      await p.getByRole("combobox", { name: "Board view" }).click();
      await p.getByRole("option", { name: /Task map/ }).click();
    } else {
      await p.getByRole("button", { name: /Task map/ }).click();
    }

    const map = p.frameLocator('iframe[title="Task map, a view of Task map"]');
    await expect(map.getByRole("button", { name: /Booking/ })).toBeVisible();
    await expect(map.getByRole("button", { name: /Pay by card/ })).toBeVisible();
    await expect(map.getByRole("button", { name: /Rate limits/ })).toBeVisible();
    await shot("example-task-map", p);

    // The board's search: a sub-task, with its parent kept (dimmed) so the tree holds.
    await p.getByLabel("Search tasks").fill("card");
    await expect(map.getByRole("button", { name: /Rate limits/ })).toHaveCount(0);
    await expect(map.getByRole("button", { name: /Pay by card/ })).toBeVisible();
    await expect(map.getByRole("button", { name: /Booking/ })).toBeVisible();
    await p.getByLabel("Search tasks").fill("");

    // A task made elsewhere shows up; one picked opens on its page.
    await own.api.call("POST", `/projects/${project.id}/tasks`, { title: "Send receipts", parent_id: booking.id });
    await map.getByRole("button", { name: /Send receipts/ }).click();
    await expect(map.getByRole("heading", { name: /Send receipts/ })).toBeVisible();
    await map.getByRole("button", { name: "Open the task" }).click();
    await expect(p.getByRole("heading", { name: "Send receipts" }).first()).toBeVisible();
  } finally {
    await own.close();
  }
});
