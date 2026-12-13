import type { JsonObject, JsonValue } from "../src/parse";
import { expect, isPhone, test, type Api } from "./fixtures";

// A workflow's own commands: they run in the background, get the chain's
// input, and what follows them goes on once they've ended, by Then or If it
// fails, with their result as {{output}}.

type Node = { id: string; state: string; label?: string; x: number; y: number; type: string; [k: string]: JsonValue | undefined };

type Workflow = { name: string; states: { id: string; name: string }[]; nodes: Node[]; edges: { from: string; to: string; on?: string }[] };

async function withCommands(api: Api, projectId: string) {
  const wf = await api.compose<Workflow>();
  const at = (id: string, type: string, extra: JsonObject, y: number, label?: string) => ({ id, state: "backlog", label, x: 0, y, type, ...extra });
  wf.nodes = [
    at("check", "button", { by: "people", input: { label: "What to check", required: false } }, 0, "Check"),
    at("run-check", "run_command", { label: "check", command: 'echo "checking $STITHY_TASK_TITLE"; printf "%s ok" "$(cat)" > "$STITHY_OUTPUT"' }, 0),
    // Its result decides where the task goes.
    at("said-ok", "if", { value: "{{output}}", test: "contains", pattern: "ok" }, 110),
    at("to-review", "move_to", { to: "review" }, 110),
    at("to-progress", "move_to", { to: "in_progress" }, 220),
    at("slow", "button", { by: "people" }, 330, "Slow"),
    at("run-slow", "run_command", { label: "slow", command: "sleep 60" }, 330),
  ];
  wf.edges = [
    { from: "check", to: "run-check" },
    { from: "run-check", to: "said-ok" },
    { from: "said-ok", to: "to-review", on: "yes" },
    { from: "said-ok", to: "to-progress", on: "no" },
    { from: "slow", to: "run-slow" },
  ];
  await api.call("PUT", `/projects/${projectId}/workflow`, wf);
}

test("a command runs in the background and its success moves the task on", async ({ page, project, api, shot }) => {
  await withCommands(api, project.id);
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Fix the login" });
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const actions = page.getByRole("toolbar", { name: "Task actions" }).filter({ visible: true });
  await actions.getByRole("button", { name: "Check" }).click();
  const dialog = page.getByRole("dialog", { name: "Check" });
  await expect(dialog).toContainText('run “check” (echo "checking');
  await dialog.getByLabel("What to check").fill("the form");
  await dialog.getByRole("button", { name: "Check" }).click();

  // It succeeded and said "ok": the If moved the task to Review.
  await expect.poll(async () => (await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state).toBe("review");

  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  const story = page.getByRole("navigation", { name: "Timeline" });
  const entry = story.getByRole("button", { name: /“check” succeeded in/ });
  await expect(entry).toBeVisible();
  // The move it caused is a quiet line: nothing of its own to open.
  await expect(story.getByText(/“check” succeeded: Backlog → Review/)).toBeVisible();
  await entry.click();
  // The command as written, and its whole output.
  await expect(page.getByLabel("The command")).toContainText('echo "checking $STITHY_TASK_TITLE"');
  await expect(page.locator('pre[aria-label="check v1"]')).toContainText("checking Fix the login");
  await shot("command-log");
});

test("a running command shows on the task and can be stopped", async ({ page, project, api, shot }) => {
  await withCommands(api, project.id);
  const task = await api.call<{ id: string }>("POST", `/projects/${project.id}/tasks`, { title: "Slow one" });
  await api.call("POST", `/tasks/${task.id}/buttons/slow`, {});
  await page.goto(`/p/${project.id}/tasks/${task.id}`);
  const running = page.getByRole("region", { name: "Running commands" });
  await expect(running).toContainText("Running “slow”");
  await shot("command-running");
  await running.getByRole("button", { name: "Stop" }).click();
  await expect(running).toHaveCount(0);

  if (isPhone(page)) await page.getByRole("tab", { name: "Timeline" }).click();
  await expect(page.getByRole("navigation", { name: "Timeline" }).getByText(/Stopped “slow” after/)).toBeVisible();
  expect((await api.call<{ state: string }>("GET", `/tasks/${task.id}`)).state).toBe("backlog");
});

test("the editor wires a command's outcomes: Then into an If, If it fails into a move", async ({ page, project, api, shot }) => {
  test.skip(isPhone(page), "the canvas is for wide screens");
  await withCommands(api, project.id);
  await page.goto(`/p/${project.id}/workflow`);
  const step = (text: string | RegExp) => page.locator(".react-flow__node-step", { hasText: text });
  await expect(step('echo "checking')).toBeVisible();
  // The If says what it tests; its lines are labelled yes and no.
  await expect(step("{{output}} contains “ok”")).toBeVisible();
  await expect(page.locator(".react-flow__edgelabel-renderer").getByText("Yes", { exact: true })).toBeVisible();
  await expect(page.locator(".react-flow__edgelabel-renderer").getByText("No", { exact: true })).toBeVisible();
  await shot("workflow-branches");

  await step('echo "checking').click();
  const inspector = page.getByRole("complementary", { name: "Settings" });
  await expect(inspector.getByLabel("Command", { exact: true })).toHaveValue(/checking/);
  // One name, shown on the node and in the task's activity.
  await inspector.getByLabel("Name", { exact: true }).fill("tests");
  await inspector.getByText("What the command gets, and passes on").click();
  await expect(inspector).toContainText("STITHY_DOC_PLAN");

  // Then leads on already; If it fails has its own "+".
  const command = step("tests");
  await expect(command.getByRole("button", { name: /, then$/ })).toHaveCount(0);
  await command.getByRole("button", { name: /, if it fails$/ }).click();
  await page.getByRole("menuitem", { name: /Move the task/ }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Unsaved changes")).toBeHidden();
  const saved = await api.call<Workflow>("GET", `/projects/${project.id}/workflow`);
  expect(saved.nodes.find((n) => n.id === "run-check")?.label).toBe("tests");
  expect(saved.edges.find((e) => e.from === "run-check" && e.on === "failed")).toBeTruthy();
  expect(saved.edges.find((e) => e.from === "run-check" && e.on === "done")?.to).toBe("said-ok");
});
