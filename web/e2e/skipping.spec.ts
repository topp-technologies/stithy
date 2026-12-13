import { expect, isPhone, openLane, test } from "./fixtures";

type Node = { id: string; state: string; type: string; label?: string | null; x: number; y: number; to?: string; command?: string; choices?: { name: string }[] };

type Edge = { from: string; to: string; on?: string };

interface Wf {
  nodes: Node[];
  edges: Edge[];
  origins?: { kind: string; name: string; place: { skip?: string } }[];
}

type Session = { id: string; role: string | null };

test("a skip button goes around the plan, straight to the builder", async ({ page, project, api, shot }) => {
  await api.call("PUT", `/projects/${project.id}/workflow`, await api.compose("plan", "review"));
  await page.goto(`/p/${project.id}/workflow`);

  // In the settings of the block's first state.
  const planning = await openLane(page, "Planning");
  await planning.getByRole("button", { name: "Add a skip button around Plan" }).click();
  await expect(planning.getByLabel("The skip button's caption")).toHaveValue("Skip plan");
  await planning.getByLabel("The skip button's caption").fill("Skip planning");
  await planning.getByRole("button", { name: "Add", exact: true }).click();
  await expect(planning.getByText("Skip button: “Skip planning” goes around Plan.")).toBeVisible();
  // The state before has it, next to the button into the block.
  await expect((await openLane(page, "Backlog")).getByRole("list", { name: "Buttons" })).toContainText("Skip planning");
  await shot("workflow-skip-button");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const wf = await api.call<Wf>("GET", `/projects/${project.id}/workflow`);
  expect(wf.origins?.find((o) => o.name === "Plan")?.place.skip).toBe("Skip planning");

  // A review the builder hands on to by itself has none to put one next to.
  const review = await openLane(page, "Code review");
  await review.getByRole("button", { name: /^Add a skip button around/ }).click();
  await review.getByRole("button", { name: "Add", exact: true }).click();
  await expect(review.getByText(/on their own/)).toBeVisible();

  // A task skips planning: the builder starts on it in Building.
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Fix the typo" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  await page.getByRole("button", { name: "Skip planning", exact: true }).filter({ visible: true }).click();
  await page.getByRole("dialog", { name: /Skip planning/ }).getByRole("button", { name: "Skip planning", exact: true }).click();
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state).toBe("building");
  await expect.poll(async () => (await api.call<Session[]>("GET", `/tasks/${task.id}/sessions`)).map((s) => s.role)).toEqual(["builder"]);
});

test("a script decides that a small change skips the review", async ({ page, project, api, shot }) => {
  const wf = await api.compose<Wf>("review");
  // After the builder's summary, a script decides: "skip_review" goes straight to Done.
  const save = wf.edges.find((e) => wf.nodes.find((n) => n.id === e.to)?.type === "move_to" && wf.nodes.find((n) => n.id === e.from)?.type === "capture_document")!;
  const from = wf.nodes.find((n) => n.id === save.from)!;
  wf.nodes.push(
    { id: "small", state: from.state, type: "decide_by_script", label: "Small change?", x: from.x + 300, y: from.y, command: "echo skip_review", choices: [{ name: "review" }, { name: "skip_review" }] },
    { id: "to_done", state: from.state, type: "move_to", x: from.x + 600, y: from.y + 110, to: "done" },
  );
  wf.edges = [...wf.edges.filter((e) => e !== save), { from: save.from, to: "small" }, { from: "small", to: save.to, on: "review" }, { from: "small", to: "to_done", on: "skip_review" }];
  await api.call("PUT", `/projects/${project.id}/workflow`, wf);

  // The canvas shows a circle for each way, and the settings name them.
  if (!isPhone(page)) {
    await page.goto(`/p/${project.id}/workflow`);
    const node = page.locator(".react-flow__node-step", { hasText: "Small change?" });
    await expect(node).toContainText("Skip review");
    await expect(node.locator(".react-flow__handle-right")).toHaveCount(3);
    await node.click();
    const inspector = page.getByRole("complementary", { name: "Settings" });
    await expect(inspector.getByLabel("Way 2")).toHaveValue("skip_review");
    await expect(inspector.getByRole("group", { name: "Skip review" })).toContainText("Move to Done");
    await shot("workflow-decide-by-script");
  }

  // Building's settings say that it decides.
  await page.goto(`/p/${project.id}/workflow`);
  await expect((await openLane(page, "Building")).getByRole("button", { name: "Decides by a script: Review / Skip review" })).toBeVisible();

  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Fix a typo" });
  await api.call("POST", `/tasks/${task.id}/buttons/start`, {});
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state, { timeout: 20_000 }).toBe("done");
  await page.goto(`/p/${project.id}/tasks/${task.id}`);

  // A phone shows the timeline on a tab of its own.
  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  await expect(page.getByText(/“Small change\?” decided: Skip review/).filter({ visible: true }).first()).toBeVisible();
});
