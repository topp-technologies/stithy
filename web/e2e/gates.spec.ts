import type { Locator, Page } from "@playwright/test";

import type { FlowEdge, FlowNode, TaskButton } from "../src/gen";
import { expect, isPhone, test, type Api } from "./fixtures";

/** Pans the workflow canvas until `target` is on screen (clicks can't scroll it there). */
async function panTo(page: Page, target: Locator) {
  const height = page.viewportSize()!.height;

  for (let i = 0; i < 30; i++) {
    const box = await target.boundingBox();

    if (box && box.y > 160 && box.y + box.height < height - 80) return;
    await page.mouse.move(Math.min(600, page.viewportSize()!.width / 2), Math.min(500, height / 2));
    await page.mouse.wheel(0, box && box.y < 160 ? -200 : 200);
    await page.waitForTimeout(60);
  }
}

type Wf = { states: { id: string; name: string }[]; nodes: FlowNode[]; edges: FlowEdge[] };

type Task = { id: string; state: string; buttons: TaskButton[] };

/** The simple kanban (no agents), its third state letting a task in only once it has a summary. */
async function gated(api: Api, project: string) {
  const wf = await api.compose<Wf>();
  const review = wf.states[2]!;
  wf.nodes.push({ id: "has_summary", state: review.id, type: "require", label: "Has a summary", value: "{{doc.summary}}", test: "empty", pattern: "", not: true, x: 0, y: 0 });
  // A button in the state before that moves there.
  const building = wf.states[1]!;
  wf.nodes.push({ id: "send", state: building.id, type: "button", label: "Send to review", by: "people", x: 0, y: 400 });
  wf.nodes.push({ id: "to_review", state: building.id, type: "move_to", to: review.id, x: 300, y: 400 });
  wf.edges.push({ from: "send", to: "to_review", on: "done" });
  await api.call("PUT", `/projects/${project}/workflow`, wf);

  return wf;
}

test("a gate keeps a task out of its state until it holds, and an owner may move it anyway", async ({ page, project, api, shot }) => {
  const wf = await gated(api, project.id);
  const doing = wf.states[1]!;
  const created = await api.call<Task>("POST", `/projects/${project.id}/tasks`, { title: "Book rooms by the hour" });
  // Into the first state after the backlog: no gate there.
  await api.call("POST", `/tasks/${created.id}/move`, { state: doing.id });

  const review = wf.states[2]!;
  // An agent's or the API's move is refused with the reason (HTTP 409).
  const answer = await api.call("POST", `/tasks/${created.id}/move`, { state: review.id }).catch((e: Error) => e.message);
  expect(answer).toContain(": 409 ");
  expect(answer).toContain('"refusal"');
  expect(answer).toContain("doc.summary is empty");

  // On the task page: its button that leads there says why, and the task stays.
  const task = await api.call<Task>("GET", `/tasks/${created.id}`);
  const send = task.buttons.find((b) => b.to === review.id)!;
  await page.goto(`/p/${project.id}/tasks/${created.id}`);
  await page.getByRole("button", { name: send.label, exact: true }).filter({ visible: true }).first().click();

  // A button that asks or explains first: pressed in its dialog.
  if (send.input || send.steps.length > 0) await page.getByRole("dialog").getByRole("button", { name: send.label, exact: true }).click();
  const refused = page.getByRole("alert", { name: "Not moved" }).filter({ visible: true }).first();
  await expect(refused).toContainText(`It stays in ${doing.name}: ${review.name}'s gate said no`);
  await expect(refused).toContainText("Has a summary: doc.summary is empty");
  await shot("gates-refused");
  expect((await api.call<Task>("GET", `/tasks/${created.id}`)).state).toBe(doing.id);

  // The timeline says so (on a phone, behind its tab).
  const story = async () => (await api.call<{ entries: { kind: string; title: string }[] }>("GET", `/tasks/${created.id}/story`)).entries.filter((e) => e.kind === "gate").map((e) => e.title);
  await expect.poll(story).toEqual([`not moved to ${review.name}`, `Send to review: not moved to ${review.name}`]);

  if (!isPhone(page)) await expect(page.getByText(`Send to review: not moved to ${review.name}`).filter({ visible: true }).first()).toBeVisible();

  // The test user owns the project: Move anyway takes it in, noted.
  await refused.getByRole("button", { name: "Move anyway (owners)" }).click();
  await expect.poll(async () => (await api.call<Task>("GET", `/tasks/${created.id}`)).state).toBe(review.id);
  await expect.poll(story).toContain(`Send to review: moved to ${review.name} past its gates`);
});

test("the workflow editor adds a gate to a state, unwired", async ({ page, project, api }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("review"));
  await page.goto(`/p/${project.id}/workflow`);

  const add = page.getByRole("button", { name: "Add a trigger to Code review" });
  await panTo(page, add);
  await add.click();
  const menu = page.getByRole("menu");
  await expect(menu).toContainText("Gates: before a task enters");
  await menu.getByRole("menuitem", { name: "CI passed" }).click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.getByRole("group", { name: /When it can't tell/ }).getByRole("radio", { name: "Refuse the move" })).toBeChecked();
  await expect(inspector).toContainText("Every move into Code review asks it");
  // Gates guard a state: "Any state" isn't one.
  await expect(inspector.getByLabel("Belongs to").locator("option", { hasText: "Any state" })).toHaveCount(0);

  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(async () => (await api.call<Wf>("GET", `/projects/${project.id}/workflow`)).nodes.some((n) => n.type === "checks_passed")).toBe(true);
});
