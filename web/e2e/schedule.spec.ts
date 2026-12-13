import type { Workflow } from "../src/api";
import { expect, isPhone, test } from "./fixtures";

// The workflow's time trigger: "Waiting longer than". (Work on a schedule is an automation's.)

test("the editor adds a wait", async ({ page, project, api }) => {
  test.skip(isPhone(page), "the canvas is for wide screens");
  await page.goto(`/p/${project.id}/workflow`);

  // The trigger list offers no schedule any more.
  await page.getByRole("button", { name: "Add a trigger to Review" }).click();
  await expect(page.getByRole("menuitem", { name: "On a schedule" })).toHaveCount(0);
  await page.getByRole("menuitem", { name: "Waiting longer than" }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await inspector.getByLabel("Longer than").fill("0");
  await expect(inspector.getByText("A whole number, from 1 minute to 30 days.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
  await inspector.getByLabel("Longer than").fill("2");
  await inspector.getByLabel("Unit").click();
  await page.getByRole("option", { name: "hours" }).click();
  await expect(page.locator(".react-flow__node-step", { hasText: "longer than 2 h" })).toBeVisible();

  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const saved = await api.call<Workflow>("GET", `/projects/${project.id}/workflow`);
  expect(saved.nodes.some((n) => n.type === "waited" && n.minutes === 120)).toBe(true);
});

test("a task waiting longer than a minute moves on", async ({ project, api }) => {
  test.setTimeout(120_000);
  const wf = await api.call<Workflow>("GET", `/projects/${project.id}/workflow`);
  const node = { label: null, x: 0, y: 0 };
  await api.call("PUT", `/projects/${project.id}/workflow`, {
    ...wf,
    nodes: [
      { ...node, id: "stale", state: "backlog", type: "waited", minutes: 1 },
      { ...node, id: "move", state: "backlog", type: "move_to", to: "in_progress" },
    ],
    edges: [{ from: "stale", to: "move" }],
  });
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Sits too long" });

  await expect
    .poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state, { timeout: 100_000, intervals: [2000] })
    .toBe("in_progress");
  const events = await api.call<{ message: string }[]>("GET", `/tasks/${task.id}/events`);
  expect(events.some((e) => e.message.includes("Waiting longer than 1 min"))).toBe(true);
});
