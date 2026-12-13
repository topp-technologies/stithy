import { expect, test } from "../fixtures";

// A company's own trackers come with Stithy: they have their form like the others.

test("a company's own trackers can be connected", async ({ page, project }) => {
  await page.goto(`/p/${project.id}/settings#connections`);
  await page.getByRole("button", { name: "Add a connection" }).click();
  const dialog = page.getByRole("dialog", { name: "Add a connection" });

  for (const tracker of ["Jira Data Center", "Bitbucket"]) {
    await dialog.getByRole("radio", { name: tracker }).click();
    await expect(dialog.getByLabel("Token")).toBeVisible();
  }
});
