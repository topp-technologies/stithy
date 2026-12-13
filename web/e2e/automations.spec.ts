import type { FrameLocator, Page } from "@playwright/test";

import { choose, expect, isPhone, test, type Api, type RequestBody } from "./fixtures";

// Automations: work that starts by itself, the automations plugin's page
// (in its frame).

interface Saved {
  automation: { id: string };
  token: string | null;
}

interface Run {
  state: string;
  task_id: string | null;
  session_id?: string | null;
  input?: string | null;
}

/** The page's frame. */
const automations = (page: Page): FrameLocator => page.frameLocator('iframe[title="Automations, a view of Automations"]');

/** The page's address: the list, or (`at`) "new" or an automation's id. */
const pageOf = (projectId: string, at?: string) => `/p/${projectId}/views/automations/automations${at ? `?at=${encodeURIComponent(at)}` : ""}`;

const allowed = new WeakSet<Api>();

/** Automations' API, as its page calls it; the person has let it act as them (runs that start by themselves run as their author). */
async function auto<T = null>(api: Api, projectId: string, method: string, path: string, body?: RequestBody): Promise<T> {
  if (!allowed.has(api)) {
    await api.call("PUT", "/plugins/automations/delegation", { scopes: ["tasks.read", "tasks.write", "agents.start", "code.write"] });
    allowed.add(api);
  }

  return api.call<T>("POST", "/plugins/automations/call", { project: projectId, view: "automations", name: "api", args: { method, path, body: body ?? null } });
}

/** Create or Save; the first time Stithy asks to let Automations act as the person, which they do. */
async function save(page: Page, ui: FrameLocator, name: "Create" | "Save" = "Create") {
  await ui.getByRole("button", { name, exact: true }).click();
  const ask = page.getByRole("dialog", { name: "Let Automations act as you?" });

  await ask
    .getByRole("button", { name: "Let it" })
    .click({ timeout: 3000 })
    .catch(() => null);
}

/** Opens a trigger's or step's settings on the canvas (a phone's has one node a row). */
async function open(ui: FrameLocator, name: string) {
  await closeSettings(ui);
  await ui.locator(".react-flow__node").filter({ hasText: name }).first().click();

  return ui.getByRole("complementary", { name: "Settings" });
}

/** Closes the settings (on a phone they take half the canvas). */
/** A new automation starts empty: a webhook that starts an agent, added as a person would. */
async function begin(ui: FrameLocator) {
  await ui.getByRole("button", { name: "Add a trigger" }).click();
  await ui.getByRole("menuitem", { name: /^A webhook/ }).click();
  await ui.getByRole("button", { name: "Add a step", exact: true }).click();
  await ui.getByRole("menuitem", { name: /^Start an agent/ }).click();
  await closeSettings(ui);
}

async function closeSettings(ui: FrameLocator) {
  const panel = ui.getByRole("complementary", { name: "Settings" });

  if (await panel.isVisible()) await panel.getByRole("button", { name: "Close" }).click();
}

test("the tab: make an automation in its editor, run it now, open what it made", async ({ page, project, shot }) => {
  const ui = automations(page);
  await page.goto(`/p/${project.id}/board`);

  // In the header bar, or under More on a phone.
  if (isPhone(page)) {
    await page.getByRole("navigation", { name: "Applications" }).getByRole("button", { name: "More" }).click();
    await page.getByRole("dialog", { name: "More" }).getByRole("link", { name: "Automations" }).click();
  } else {
    await page.getByRole("navigation", { name: "Applications" }).getByRole("link", { name: "Automations" }).click();
  }

  await expect(page).toHaveURL(new RegExp(`/p/${project.id}/views/automations/automations$`));
  await expect(ui.getByText("No automations yet")).toBeVisible();

  // Its tab is lit (on a desktop), and its button is in the bar above the page.
  if (!isPhone(page)) await expect(page.getByRole("navigation", { name: "Applications" }).getByRole("link", { name: "Automations" })).toHaveAttribute("aria-current", "page");

  await page.getByRole("button", { name: "New automation" }).click();
  await expect(page).toHaveURL(/\?at=new$/);
  // It starts empty, on the canvas (there is no other view), asking what starts it.
  await expect(ui.getByRole("button", { name: "List" })).toHaveCount(0);
  await expect(ui.getByText(/^What starts it: a schedule/)).toBeVisible();
  await expect(ui.locator(".react-flow__node")).toHaveCount(0);
  await begin(ui);
  await ui.locator("#automation-name").fill("Weekly triage");

  let panel = await open(ui, "A webhook");
  await choose(panel.getByLabel("Type", { exact: true }), "On a schedule");
  // The schedule in words, with its next runs.
  await choose(panel.getByLabel("Runs", { exact: true }), "Weekly");
  await choose(panel.getByLabel("On", { exact: true }), "Monday");
  await expect(panel.getByText("Mondays at 09:00")).toBeVisible();
  // The time on the 24-hour clock, as the summary says it (a browser's time field may use 12 hours).
  await expect(panel.getByLabel("At, hour")).toHaveText(/09/);
  await choose(panel.getByLabel("At, hour"), "14");
  await choose(panel.getByLabel("At, minute"), "30");
  await expect(panel.getByText("Mondays at 14:30")).toBeVisible();
  // The next runs on the same clock as the summary.
  await expect(panel.getByText(/^Next: .*14:30/)).toBeVisible();
  await choose(panel.getByLabel("At, hour"), "09");
  await choose(panel.getByLabel("At, minute"), "00");
  await expect(panel.getByText("Mondays at 09:00")).toBeVisible();

  panel = await open(ui, "Start an agent");
  await choose(panel.getByLabel("Type", { exact: true }), "Create a task");
  await panel.getByLabel("Title").fill("Triage {{date}}");
  await expect(ui.locator(isPhone(page) ? "body" : ".react-flow__node").getByText("Create a task").first()).toBeVisible();
  await shot("team-automation-new");
  await closeSettings(ui);
  await save(page, ui);
  await expect(page).not.toHaveURL(/at=new/);
  await expect(ui.locator("[data-unsaved]")).toHaveCount(0);
  // What was done before Create can still be undone.
  await expect(ui.getByRole("button", { name: "Undo", exact: true })).toBeEnabled();

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "Weekly triage" });
  await expect(card).toContainText("Mondays at 09:00");
  // Within the week by its day, not a date that would look stale in a picture; a week away (a Monday after nine) by its date.
  await expect(card).toContainText(/next (today|tomorrow|Mon(, \w+ \d+,)?) 09:00/);
  // Its placeholders filled in as a run now would.
  await expect(card).toContainText(/Creates “Triage \d{4}-\d{2}-\d{2}”/);
  await card.getByRole("button", { name: "Run now" }).click();
  await expect(card.getByRole("button", { name: /Last run/ })).toContainText("Done", { timeout: 15_000 });
  await card.getByRole("button", { name: /Last run/ }).click();
  const runs = card.getByRole("list", { name: "Runs" });
  await expect(runs).toContainText("Run now");
  await shot("team-automation-runs");
  await runs.getByRole("button", { name: "Open the task" }).click();
  await expect(page).toHaveURL(/\/tasks\//);
  await expect(page.getByRole("heading", { name: /Triage \d{4}-\d{2}-\d{2}/ }).first()).toBeVisible();

  // Edit opens the editor again, with what was saved.
  await page.goto(pageOf(project.id));
  await card.getByRole("button", { name: "Edit" }).click();
  await expect(ui.locator("#automation-name")).toHaveValue("Weekly triage");
});

test("a webhook to triage: an agent looks into it, then a task gets its findings", async ({ page, project, api }) => {
  const ui = automations(page);
  await page.goto(pageOf(project.id, "new"));
  await begin(ui);
  await ui.locator("#automation-name").fill("CI triage");
  let panel = await open(ui, "Start an agent");
  await panel.getByLabel("Prompt").fill("Look into: {{input}}");
  // After the agent, by Then: a new step, which opens.
  await panel.getByRole("button", { name: "Add where it goes on to: then" }).click();
  await ui.getByRole("menu", { name: "Then, go on to" }).getByRole("menuitem", { name: "Create a task" }).click();
  panel = ui.getByRole("complementary", { name: "Settings" });
  await expect(panel.getByLabel("Type", { exact: true })).toHaveText(/Create a task/);
  await panel.getByLabel("Title").fill("Red: {{input}}");
  await panel.getByLabel("Description").fill("{{output}}");
  await panel.getByLabel("Name", { exact: true }).fill("File the findings");
  await expect(panel.getByText("File the findings").first()).toBeVisible();

  // Nothing is wider than the window, on a phone too.
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);

  await closeSettings(ui);

  await expect(ui.locator(".react-flow__edge")).toHaveCount(2);

  await save(page, ui);
  // The new webhook's address, shown once.
  const info = ui.getByRole("dialog", { name: "Webhook of CI triage" });
  const curl = (await info.locator("code").last().textContent()) ?? "";
  const hook = /\/api\/plugins\/automations\/hooks\/run\/[^\s']+/.exec(curl)?.[0];
  expect(hook).toBeTruthy();
  await info.getByRole("button", { name: "Close" }).first().click();
  const id = /[?&]at=([^&]+)/.exec(page.url())?.[1] ?? "";

  expect((await page.request.post(hook!, { data: "main is red" })).status()).toBe(202);
  await expect
    .poll(async () => JSON.stringify((await auto<Run[]>(api, project.id, "GET", `/automations/${id}/runs`))[0]), { timeout: 30_000 })
    .toContain('"state":"succeeded"');

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "CI triage" });
  await expect(card).toContainText("Start an agent “Look into: ‹input›” → File the findings");
  await card.getByRole("button", { name: /Last run/ }).click();
  const steps = card.getByRole("list", { name: "Steps" });
  await expect(steps.getByRole("listitem")).toHaveCount(2);
  await expect(steps.getByRole("listitem").nth(1)).toContainText("File the findings");
  await steps.getByRole("listitem").nth(1).getByRole("button", { name: "Open the task" }).click();
  await expect(page.getByRole("heading", { name: "Red: main is red" }).first()).toBeVisible();
  // The agent's last answer.
  await expect(page.getByText("echo: Look into: main is red").first()).toBeVisible();
});

test("a failing step goes on by its failure branch, and the run still succeeds", async ({ page, project, api }) => {
  const ui = automations(page);

  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "Flaky",
    enabled: true,
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "webhook" },
        { id: "a", x: 300, y: 0, type: "run_command", label: "Run the tests", command: "echo FAIL; exit 3" },
        { id: "b", x: 600, y: 110, type: "run_command", label: "Say so", command: 'echo "it failed: $(cat)"' },
      ],
      edges: [
        { from: "t", to: "a", on: "done" },
        { from: "a", to: "b", on: "failed" },
      ],
    },
  });

  await auto(api, project.id, "POST", `/automations/${saved.automation.id}/run`, {});
  await expect
    .poll(async () => (await auto<Run[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`))[0]?.state, { timeout: 15_000 })
    .toBe("succeeded");

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "Flaky" });
  await card.getByRole("button", { name: /Last run/ }).click();
  const steps = card.getByRole("list", { name: "Steps" });
  await expect(steps.getByRole("listitem").nth(0)).toContainText("Failed");
  await expect(steps.getByRole("listitem").nth(1)).toContainText("Done");
  await steps.getByRole("listitem").nth(1).getByText("Output").click();
  await expect(steps).toContainText("it failed: FAIL");

  // In the editor the failure branch is labelled.
  await card.getByRole("button", { name: "Edit" }).click();

  await expect(ui.locator(".react-flow__edge-label, .react-flow__edgelabel-renderer").getByText("If it fails", { exact: true })).toBeVisible();
});

test("an agent that says it couldn't do it takes the failure branch, with why", async ({ page, project, api }) => {
  const ui = automations(page);

  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "Try to fix",
    enabled: true,
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "webhook" },
        // The demo agent reports a failure through its Stithy tool.
        { id: "a", x: 300, y: 0, type: "start_session", label: "Fix it", harness: "claude", prompt: "fail {{input}}" },
        { id: "ok", x: 600, y: 0, type: "create_task", label: "Fixed", title: "Fixed" },
        { id: "no", x: 600, y: 110, type: "create_task", label: "Ask someone", title: "Stuck on CI", description: "{{output}}" },
      ],
      edges: [
        { from: "t", to: "a", on: "done" },
        { from: "a", to: "ok", on: "done" },
        { from: "a", to: "no", on: "failed" },
      ],
    },
  });

  await auto(api, project.id, "POST", `/automations/${saved.automation.id}/run`, { input: "the tests still fail on ARM" });
  await expect
    .poll(async () => (await auto<Run[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`))[0]?.state, { timeout: 30_000 })
    .toBe("succeeded");

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "Try to fix" });
  await card.getByRole("button", { name: /Last run/ }).click();
  const steps = card.getByRole("list", { name: "Steps" });
  await expect(steps.getByRole("listitem")).toHaveCount(2);
  await expect(steps.getByRole("listitem").nth(0)).toContainText("Failed");
  await expect(steps.getByRole("listitem").nth(0)).toContainText("the agent couldn't do it: the tests still fail on ARM");
  await steps.getByRole("listitem").nth(1).getByRole("button", { name: "Open the task" }).click();
  await expect(page.getByRole("heading", { name: "Stuck on CI" }).first()).toBeVisible();
  await expect(page.getByText("the tests still fail on ARM").first()).toBeVisible();

  // Stop the agent it started.
  const [last] = await auto<{ session_id: string | null }[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`);

  if (last?.session_id) await api.call("POST", `/sessions/${last.session_id}/stop`);
});

test("a webhook starts it with its body, and a paused one doesn't", async ({ page, project, api }) => {
  const ui = automations(page);

  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "From CI",
    enabled: true,
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "webhook" },
        { id: "a", x: 300, y: 0, type: "run_command", command: 'echo "got: $STITHY_INPUT"' },
      ],
      edges: [{ from: "t", to: "a", on: "done" }],
    },
  });

  const hook = `/api/plugins/automations/hooks/run/${saved.token ?? ""}`;
  const res = await page.request.post(hook, { data: "main is red" });
  expect(res.status()).toBe(202);

  await expect
    .poll(async () => (await auto<Run[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`))[0]?.state, { timeout: 15_000 })
    .toBe("succeeded");

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "From CI" });
  await expect(card).toContainText("When its webhook is called");
  await card.getByRole("button", { name: /Last run/ }).click();
  await card.getByText("Output").click();
  await expect(card).toContainText("got: main is red");

  await card.getByRole("button", { name: "Pause" }).click();
  await expect(card).toContainText("Paused");
  expect((await page.request.post(hook, { data: "x" })).status()).toBe(404);

  // Run now as the webhook takes a sample body; paused, it says it runs once.
  await card.getByRole("button", { name: "Run now" }).click();
  const dialog = ui.getByRole("dialog", { name: "Run From CI" });
  await expect(dialog).toContainText("It's paused");
  await dialog.getByLabel(/What the webhook is called with/).fill("a sample");
  await dialog.getByRole("button", { name: "Run" }).click();
  await expect(dialog).toHaveCount(0);
  await expect
    .poll(async () => (await auto<Run[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`))[0]?.input, { timeout: 15_000 })
    .toBe("a sample");

  // Resumed in its editor, too.
  await card.getByRole("button", { name: "Edit" }).click();
  await ui.getByRole("button", { name: "Resume" }).click();
  await expect(ui.getByRole("button", { name: "Pause" })).toBeVisible();
  expect((await page.request.post(hook, { data: "x" })).status()).toBe(202);
});

test("a run whose agent waits at a prompt says it needs you", async ({ page, project, api }) => {
  const ui = automations(page);

  const saved = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "Asks first",
    enabled: true,
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "webhook" },
        { id: "a", x: 300, y: 0, type: "start_session", harness: "claude", prompt: "ask npm install sharp" },
      ],
      edges: [{ from: "t", to: "a", on: "done" }],
    },
  });

  await auto(api, project.id, "POST", `/automations/${saved.automation.id}/run`, {});

  await page.goto(pageOf(project.id));
  const card = ui.getByRole("listitem", { name: "Asks first" });
  await expect(card.getByRole("button", { name: /Last run/ })).toContainText("Needs you", { timeout: 30_000 });
  await expect(card).toContainText("Its agent waits for an answer");
  await card.getByRole("button", { name: "Open the agent" }).first().click();
  await expect(page).toHaveURL(/\/sessions\//);

  // Stop the agent it started.
  const [last] = await auto<{ session_id: string | null }[]>(api, project.id, "GET", `/automations/${saved.automation.id}/runs`);

  if (last?.session_id) await api.call("POST", `/sessions/${last.session_id}/stop`);
});

test("by hand, Run now asks for its text; another automation runs after it", async ({ page, project, api }) => {
  const ui = automations(page);

  const first = await auto<Saved>(api, project.id, "POST", `/projects/${project.id}/automations`, {
    name: "Triage a report",
    enabled: true,
    flow: {
      nodes: [
        { id: "t", x: 0, y: 0, type: "manual", ask: "The bug report" },
        { id: "a", x: 300, y: 0, type: "run_command", label: "Summarise", command: 'echo "summary: $(cat)"' },
      ],
      edges: [{ from: "t", to: "a", on: "done" }],
    },
  });

  // The second one is made in the editor: after the first, when it succeeds.
  await page.goto(pageOf(project.id, "new"));
  await begin(ui);
  await ui.locator("#automation-name").fill("File it");
  let panel = await open(ui, "A webhook");
  await choose(panel.getByLabel("Type", { exact: true }), "Another automation finished");
  await choose(panel.getByLabel("After"), "Triage a report");
  await panel.getByRole("checkbox", { name: "When it succeeded" }).check();
  await panel.getByRole("checkbox", { name: "When it failed" }).uncheck();
  panel = await open(ui, "Start an agent");
  await choose(panel.getByLabel("Type", { exact: true }), "Create a task");
  await panel.getByLabel("Title").fill("Filed: {{input}}");
  await closeSettings(ui);
  await save(page, ui);
  await expect(page).not.toHaveURL(/at=new/);

  await page.goto(pageOf(project.id));
  await expect(ui.getByRole("listitem", { name: "File it" })).toContainText("After “Triage a report”, when it succeeded");
  const card = ui.getByRole("listitem", { name: "Triage a report" });
  await expect(card).toContainText("By hand, asking “The bug report”");
  await card.getByRole("button", { name: "Run now" }).click();
  const dialog = ui.getByRole("dialog", { name: "Run Triage a report" });
  await expect(dialog.getByRole("button", { name: "Run" })).toBeDisabled();
  await dialog.getByLabel("The bug report").fill("Export drops rows");
  await dialog.getByRole("button", { name: "Run" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(card.getByRole("button", { name: /Last run/ })).toContainText("Done", { timeout: 15_000 });

  // The other one started with what it passed on.
  const after = ui.getByRole("listitem", { name: "File it" });
  await expect(after.getByRole("button", { name: /Last run/ })).toContainText("Done", { timeout: 15_000 });
  await after.getByRole("button", { name: /Last run/ }).click();
  await expect(after.getByRole("list", { name: "Runs" })).toContainText("“Triage a report” succeeded");
  // What came in stays with the run.
  await after.getByText("What came in").first().click();
  await expect(after.getByRole("list", { name: "Runs" })).toContainText("summary: Export drops rows");
  await expect.poll(async () => (await api.call<{ tasks: { title: string }[] }>("GET", `/projects/${project.id}/board`)).tasks.map((t) => t.title)).toContain("Filed: summary: Export drops rows");
  expect(first.token).toBeNull();

  // Run now in the editor shows its run there, as it goes.
  await page.goto(pageOf(project.id, first.automation.id));
  await ui.getByRole("button", { name: "Run now" }).click();
  await ui.getByRole("dialog", { name: "Run Triage a report" }).getByLabel("The bug report").fill("Import hangs");
  await ui.getByRole("dialog", { name: "Run Triage a report" }).getByRole("button", { name: "Run" }).click();
  const here = ui.getByRole("region", { name: "This run" });
  await expect(here).toContainText("Done", { timeout: 15_000 });
  await here.getByText("What came in").click();
  await expect(here).toContainText("Import hangs");
});

test("leaving the editor with changes asks first; issue filters show on the card", async ({ page, project }) => {
  const ui = automations(page);
  await page.goto(pageOf(project.id, "new"));
  await begin(ui);
  await ui.locator("#automation-name").fill("Crashes");
  let panel = await open(ui, "A webhook");
  await choose(panel.getByLabel("Type", { exact: true }), "An issue on the tracker");
  await panel.getByLabel("With a label (any of)").fill("bug, area/*");
  await panel.getByLabel("Title or description matches").fill("crash(");
  panel = await open(ui, "Start an agent");
  await choose(panel.getByLabel("Type", { exact: true }), "Create a task");
  await panel.getByLabel("Title").fill("Look at {{input}}");
  await closeSettings(ui);
  // A bad expression is refused, saying where.
  await save(page, ui);
  await expect(ui.getByText(/“Title or description matches”: the pattern isn't a regular expression \(unclosed group\)/)).toBeVisible();
  panel = await open(ui, "An issue on the tracker");
  await panel.getByLabel("Title or description matches").fill("crash|panic");
  await closeSettings(ui);

  // Leaving now asks; staying keeps the changes.
  await ui.getByRole("button", { name: "Back" }).click();
  const dialog = ui.getByRole("dialog", { name: "Leave without saving your changes to the automation?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(ui.locator("#automation-name")).toHaveValue("Crashes");
  await save(page, ui);
  await expect(page).not.toHaveURL(/at=new/);

  await page.goto(pageOf(project.id));
  await expect(ui.getByRole("listitem", { name: "Crashes" })).toContainText("labelled bug or area/*, matching /crash|panic/");
});

test("the editor undoes and redoes; a step goes on to one that's already there", async ({ page, project }) => {
  const ui = automations(page);
  await page.goto(pageOf(project.id, "new"));
  const undo = ui.getByRole("button", { name: "Undo", exact: true });
  const redo = ui.getByRole("button", { name: "Redo", exact: true });
  await expect(undo).toBeDisabled();
  await begin(ui);

  // A new step after the agent, then the agent's failure goes on to it too.
  let panel = await open(ui, "Start an agent");
  await panel.getByRole("button", { name: "Add where it goes on to: then" }).click();
  await ui.getByRole("menu", { name: "Then, go on to" }).getByRole("menuitem", { name: "Create a task" }).click();
  panel = await open(ui, "Start an agent");
  await panel.getByRole("button", { name: "Add where it goes on to: if it fails" }).click();
  const existing = ui.getByRole("menu", { name: "If it fails, go on to" }).getByRole("group", { name: "An existing step" });
  await existing.getByRole("menuitem", { name: "Create a task" }).click();
  await expect(panel.getByRole("group", { name: "If it fails" }).getByRole("button", { name: "Create a task", exact: true })).toBeVisible();
  // With a step after Then, another one there runs alongside it.
  await expect(panel.getByRole("group", { name: "Then" }).getByRole("button", { name: "Add a step alongside: then" })).toBeVisible();

  // Typing in the prompt is one change.
  await panel.getByLabel("Prompt").pressSequentially("Look");
  await undo.click();
  await expect(panel.getByLabel("Prompt")).toHaveValue("");
  await redo.click();
  await expect(panel.getByLabel("Prompt")).toHaveValue("Look");

  // Deleting the step is at once, and undone with both connections.
  panel = await open(ui, "Create a task");
  await panel.getByRole("button", { name: "Delete the step" }).click();
  await expect(panel).toBeHidden();
  await page.keyboard.press("ControlOrMeta+z");
  panel = await open(ui, "Start an agent");
  await expect(panel.getByRole("group", { name: "Then" }).getByRole("button", { name: "Create a task", exact: true })).toBeVisible();
  await expect(panel.getByRole("group", { name: "If it fails" }).getByRole("button", { name: "Create a task", exact: true })).toBeVisible();
  await closeSettings(ui);

  if (isPhone(page)) return;
  // Arranged automatically at first; by hand, Tidy up lays it out once.
  const arrange = ui.getByRole("button", { name: "Arrange automatically" });
  await expect(arrange).toHaveAttribute("aria-pressed", "true");
  await expect(ui.getByRole("button", { name: "Tidy up" })).toBeHidden();
  await arrange.click();
  await expect(ui.getByRole("button", { name: "Tidy up" })).toBeVisible();
  // The choice stays, in this browser (Stithy keeps it for the frame).
  await expect.poll(() => page.evaluate(() => localStorage.getItem("stithy.plugin-kept.automations"))).toContain('"auto":"off"');
  await page.reload();
  await expect(ui.getByRole("button", { name: "Arrange automatically" })).toHaveAttribute("aria-pressed", "false");
});

test("steps are added and opened with the keyboard alone", async ({ page, project }) => {
  const ui = automations(page);
  await page.goto(pageOf(project.id, "new"));
  await begin(ui);
  const panel = await open(ui, "Start an agent");
  const add = panel.getByRole("button", { name: "Add where it goes on to: then" });
  await add.focus();
  await page.keyboard.press("Enter");
  // The focus goes into the menu; the arrows move it, Enter picks.
  const menu = ui.getByRole("menu", { name: "Then, go on to" });
  await expect(menu.getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("End");
  await expect(menu.getByRole("menuitem").last()).toBeFocused();
  await page.keyboard.press("Home");

  while (!(await menu.getByRole("menuitem", { name: "Run a command" }).evaluate((el) => el === document.activeElement))) await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(menu).toBeHidden();
  // The new step opens.
  await expect(panel.getByRole("textbox", { name: "Command" })).toBeVisible();

  // Tab leaves the menu and closes it.
  // (The new step's own, now open.)
  const more = panel.getByRole("button", { name: "Add where it goes on to: then" });
  await more.focus();
  await page.keyboard.press("Enter");
  await expect(menu.getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(menu).toBeHidden();

  if (isPhone(page)) return;
  await closeSettings(ui);
  // A node focused on the canvas opens with Enter, as with a click.
  await ui.getByRole("group", { name: "Start an agent", exact: true }).focus();
  await page.keyboard.press("Enter");
  await expect(ui.getByRole("complementary", { name: "Settings" }).getByRole("textbox", { name: "Prompt" })).toBeVisible();
});

test("a trigger or step added on the canvas is wired in, and an automation's name opens it", async ({ page, project }) => {
  const ui = automations(page);
  await page.goto(pageOf(project.id, "new"));
  await begin(ui);

  // Another trigger starts what the first one does: no "starts nothing".
  await ui.getByRole("button", { name: "Add a trigger" }).click();
  await ui.getByRole("menuitem", { name: "By hand" }).click();
  await expect(ui.getByText(/By hand.*starts nothing/)).toHaveCount(0);
  // With the agent deleted, a new step is started by the triggers that start nothing.
  const panel = await open(ui, "Start an agent");
  await panel.getByRole("button", { name: "Delete the step" }).click();
  await ui.getByRole("button", { name: "Add a step", exact: true }).click();
  await ui.getByRole("menuitem", { name: "Run a command" }).click();
  await expect(ui.getByText(/isn't connected to a trigger|starts nothing/)).toHaveCount(0);
  await ui.getByRole("complementary", { name: "Settings" }).getByLabel("Command").fill("echo hi");

  await ui.locator("#automation-name").fill("Wired in");
  await save(page, ui);
  await expect(page).not.toHaveURL(/at=new/);
  await page.goto(pageOf(project.id));
  await ui.getByRole("listitem", { name: "Wired in" }).getByRole("button", { name: "Wired in" }).click();
  await expect(ui.locator("#automation-name")).toHaveValue("Wired in");
  // Its two ways on each have a button that adds a step, apart from each other (a phone's are 44px tall).
  const [then, fails] = await Promise.all(["then", "if it fails"].map((on) => ui.getByRole("button", { name: new RegExp(`^Add a step after Run a command.*, ${on}$`) }).boundingBox()));
  expect(then && fails && (then.x + then.width <= fails.x || fails.x + fails.width <= then.x || then.y + then.height <= fails.y)).toBe(true);

  // More steps come from plugins: the menu's foot leads to them.
  await ui.getByRole("button", { name: "Add a step", exact: true }).click();
  await ui.getByRole("menuitem", { name: /More steps from plugins/ }).click();
  await expect(page).toHaveURL(/\/marketplace\/automation$/);
  await expect(page.getByRole("navigation", { name: "Categories" }).getByRole("link", { name: /Workflows & automations/ })).toHaveAttribute("aria-current", "page");
});

test("a ready-made automation from the marketplace goes into the project picked, paused", async ({ page, project, shot }) => {
  await page.goto(pageOf(project.id));
  await expect(automations(page).getByText("No automations yet")).toBeVisible();

  // The page's bar leads to the marketplace's Automations, a category the plugin adds.
  if (isPhone(page)) await page.goto("/marketplace/automations.automation");
  else await page.getByRole("button", { name: "Marketplace" }).click();
  await expect(page).toHaveURL(/\/marketplace\/automations\.automation$/);
  await expect(page.getByRole("heading", { name: "Automations", level: 1 })).toBeVisible();
  const card = page.getByRole("list", { name: "Automations" }).getByRole("listitem").filter({ hasText: "Weekly dependency check" });
  await shot("marketplace-automations", page);

  await card.getByRole("button", { name: "Add Weekly dependency check" }).click();
  const dialog = page.getByRole("dialog", { name: "Add Weekly dependency check" });
  await choose(dialog.getByRole("combobox", { name: "Project" }), project.name);
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await card.getByRole("link", { name: "Added: open it" }).click();

  // Its editor opens; in the list it is paused.
  await expect(page).toHaveURL(/\?at=/);
  await page.goto(pageOf(project.id));
  await expect(automations(page).getByText("Weekly dependency check")).toBeVisible();
});
