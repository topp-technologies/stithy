import { expect, test, turnView } from "./fixtures";

// A task split into sub-tasks: each a task of its own that names its parent.

type Task = { id: string; number: number; parent_id: string | null; state: string };

test("a task lists its sub-tasks, and a sub-task names its parent", async ({ page, project, api, shot }) => {
  const parent = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Add login" });
  const form = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "The form", parent_id: parent.id });
  await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "The API", parent_id: parent.id });
  expect(form.parent_id).toBe(parent.id);
  expect(form.state).toBe(parent.state);

  await page.goto(`/p/${project.id}/tasks/${parent.id}`);
  const list = page.getByRole("list", { name: "Sub-tasks" });
  await expect(list.getByRole("listitem")).toHaveText([/#2\s*The form\s*Backlog/, /#3\s*The API\s*Backlog/]);
  await expect(page.getByText("0 of 2 done")).toBeVisible();
  await shot("sub-tasks");

  await list.getByRole("link", { name: /The form/ }).click();
  await expect(page.getByRole("heading", { name: "The form" })).toBeVisible();
  await page.getByRole("link", { name: `#${parent.number} Add login` }).click();
  await expect(page.getByRole("heading", { name: "Add login" })).toBeVisible();

  // The board card of the parent counts them.
  await page.goto(`/p/${project.id}/board`);
  await expect(turnView(page).getByText("2 sub-tasks").filter({ visible: true })).toBeVisible();

  // Without its parent, a sub-task is a plain task.
  await api.call("DELETE", `/tasks/${parent.id}`);
  const tasks = (await api.call<{ tasks: Task[] }>("GET", `/projects/${project.id}/board`)).tasks;
  expect(tasks.map((t) => t.parent_id)).toEqual([null, null]);
});
