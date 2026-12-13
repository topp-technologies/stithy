import { expect, test } from "../fixtures";

// Knowledge for a team: who sees an entry and
// sharing it, from buttons on the entry in Knowledge that open its dialog; the
// filter it adds there; and who reviews proposals, in its settings section.

test("an entry is limited to some people from Knowledge, knowledge marks and filters it, and the project names its reviewers", async ({ page, project, api, shot }) => {
  const knowledge = <T,>(method: string, path: string, body?: { [key: string]: string | string[] }) =>
    api.call<T>("POST", "/plugins/knowledge/call", { project: project.id, view: "entries", name: "api", args: { method, path: `/projects/${project.id}/knowledge${path}`, body: body ?? null } });

  // Another spec's policy may be reloading the plugins a moment: tried again.
  await expect(async () => {
    await knowledge<{ id: string }>("POST", "", { title: "Margins are forty percent", body: "Per finance.", category: "Requirement", sources: [] });
  }).toPass();

  // On its card in Knowledge: Who sees it… opens its dialog.
  await page.goto(`/p/${project.id}/views/knowledge/entries?at=show%3Dall`);
  const k = page.frameLocator('iframe[title="Knowledge, a view of Knowledge"]');
  const entry = k.getByRole("listitem", { name: /^K1 / });
  await entry.getByRole("button", { name: "Who sees it…" }).click();
  const dialog = page.getByRole("dialog", { name: "Who sees K1" });
  const team = dialog.frameLocator('iframe[title="Who sees it, where it is shared, a view of Knowledge"]');
  await expect(team.getByText("Margins are forty percent")).toBeVisible();
  await team.getByRole("group", { name: "Who sees it" }).getByRole("checkbox").first().check();
  await team.getByRole("button", { name: "Save" }).click();
  await expect(team.getByRole("status")).toHaveText("Saved.");
  await shot("knowledge-audience");
  await team.getByRole("button", { name: "Done" }).click();
  await expect(dialog).toBeHidden();

  // Knowledge marks it at once, and offers the filter of what is limited or shared.
  const mark = entry.getByRole("button", { name: /^Only: / });
  await expect(mark).toBeVisible();
  await k.getByRole("tab", { name: "Limited or shared (1)" }).click();
  await expect(k.getByRole("listitem", { name: /^K1 / })).toBeVisible();
  await expect(page).toHaveURL(/only/);
  // The mark opens the dialog too.
  await mark.click();
  const about = page.getByRole("dialog", { name: "K1: who sees it, where it is shared" });
  await expect(about).toBeVisible();
  await about.getByRole("button", { name: "Close" }).click();
  await expect(about).toBeHidden();

  // Share… opens it at sharing.
  await entry.getByRole("button", { name: "Share…" }).click();
  const share = page.getByRole("dialog", { name: "Share K1" });
  await expect(share.frameLocator("iframe").getByText(/There is no other project of yours|Choose a project/).first()).toBeVisible();
  await share.frameLocator("iframe").getByRole("button", { name: "Done" }).click();
  await expect(share).toBeHidden();

  // The project's reviewers, in its settings.
  await page.goto(`/p/${project.id}/settings#plugin-knowledge-team`);
  const settings = page.frameLocator('iframe[title="Reviewers and reads, a view of Knowledge"]');
  const reviewers = settings.getByRole("group", { name: "Reviewers" });
  // The link keeps the section in place while the frames above it load and grow:
  // a click as it moves may miss, so it's tried until the box is ticked.
  await expect(async () => {
    await reviewers.getByRole("checkbox").first().check({ timeout: 2000 });
  }).toPass();
  await settings.getByRole("region", { name: "Reviewers" }).getByRole("button", { name: "Save" }).click();
  await expect(settings.getByRole("region", { name: "Reviewers" }).getByRole("status")).toHaveText("Saved.");
  await expect
    .poll(async () => {
      // Other specs may have made groups, listed first: a person or a group, then.
      const { reviewers: r } = await api.call<{ reviewers: { users: string[]; groups: string[] } }>("POST", "/plugins/knowledge/call", { project: project.id, view: "team", name: "settings", args: {} });

      return r.users.length + r.groups.length;
    })
    .toBe(1);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0);
});
