import { expect, installedCard, isPhone, test } from "./fixtures";
import { ownDaemon } from "./own-daemon";
import { makeRepo } from "./repos";

// A tracker plugin turned off changes what every project can connect, so on a daemon of the test's own.
test("with its tracker plugin off, a connection waits and a new one says where to turn it on", async ({ browser, page, shot }) => {
  const own = await ownDaemon(browser, page);
  const p = own.page;

  try {
    const project = await own.api.call<{ id: string }>("POST", "/projects", { path: makeRepo(process.env.STITHY_E2E_PROJECTS!, `trackers-${process.pid}-${isPhone(page) ? "phone" : "desktop"}`) });
    await own.api.call("POST", `/projects/${project.id}/imports`, {
      tracker: "github",
      name: "acme/app",
      base_url: "http://127.0.0.1:9",
      token: "tok",
      query: "acme/app",
      options: { assignee: null, labels: null, state: "open", issues: true, pull_requests: false },
      target_state: null,
      import_labels: true,
      extra_labels: [],
      poll_minutes: 0,
      enabled: true,
    });

    // The trackers are installed plugins like the others.
    await p.goto("/marketplace/installed");
    await expect(installedCard(p, "GitHub")).toContainText("A tracker");
    await own.api.call("PUT", "/plugins/tracker-github/enabled", { enabled: false });

    await p.goto(`/p/${project.id}/settings#connections`);
    const card = p.getByRole("article", { name: "acme/app" });
    await expect(card).toContainText("Waits: no GitHub plugin is installed and on.");
    await expect(card.getByRole("link", { name: "marketplace" })).toBeVisible();
    await expect(card.getByRole("button", { name: "Sync now" })).toBeDisabled();
    await shot("connection-waits", p);

    await p.getByRole("button", { name: "Add a connection" }).click();
    const dialog = p.getByRole("dialog", { name: "Add a connection" });
    const github = dialog.getByRole("radio", { name: /^GitHub/ });
    await expect(github).toContainText("plugin off");
    await github.click();
    await expect(dialog.getByRole("alert")).toContainText("Stithy reaches GitHub through its tracker plugin, and none is installed and on.");
    await expect(dialog.getByRole("button", { name: "Connect", exact: true })).toHaveCount(0);

    // On again: the form is back.
    await own.api.call("PUT", "/plugins/tracker-github/enabled", { enabled: true });
    await p.reload();
    await expect(card.getByRole("button", { name: "Sync now" })).toBeEnabled();
    await p.getByRole("button", { name: "Add a connection" }).click();
    await dialog.getByRole("radio", { name: /^GitHub/ }).click();
    await expect(dialog.getByRole("button", { name: "Connect", exact: true })).toBeVisible();
    await dialog.getByRole("button", { name: "Cancel" }).click();

    // Nothing answers at its address: each sync fails, and the card and the tracker say so.
    await expect(card.getByRole("img", { name: "Never synced" })).toBeVisible();
    await card.getByRole("button", { name: "Sync now" }).click();
    await expect(card.getByRole("img", { name: "Failing: 1 sync" })).toBeVisible();
    await card.getByRole("button", { name: "Sync now" }).click();
    await expect(card.getByRole("img", { name: "Failing: 2 syncs in a row" })).toBeVisible();
    await expect(card).toContainText("2 syncs in a row failed, since");
    await shot("connection-failing", p);
    await p.goto("/marketplace/installed");
    await expect(installedCard(p, "GitHub")).toContainText("A project's connection to it fails to sync");
  } finally {
    await own.close();
  }
});
