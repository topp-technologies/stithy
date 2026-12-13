import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, test, type Page } from "@playwright/test";

import { packViews } from "../e2e/package";
import { beat, ffmpeg, OUT, PHONE, press, stage, STILL, still } from "./stage";
import { ALLOW, allow, atWork, backToTask, busyBoard, confirmIn, example, openSession, sendBack, sessionUrl, terminalSession, through, twoWeeks, until, waitedLong } from "./walk";

// The website's media, in this order (each scene goes on from the one before,
// on the same daemon). See README.md.

test.describe.configure({ mode: "serial" });

/** The example view in examples/plugins/pulse, packed as a person would. */
function pulse(): Buffer {
  const dir = join(dirname(fileURLToPath(import.meta.url)), "../../examples/plugins/pulse");
  const files = Object.fromEntries(readdirSync(join(dir, "view")).map((name) => [name, readFileSync(join(dir, "view", name), "utf8")]));

  return packViews(readFileSync(join(dir, "stithy-plugin.toml"), "utf8"), files);
}

const FIX = "Fix the item counter";
const FILTERS = "Add filters: All, Active, Done";

/** The board's Whose turn, in its plugin's frame. */
const turn = (page: Page) => page.frameLocator('iframe[title="Whose turn, a view of Whose turn"]');
const CLEAR = "Add a Clear done button";
const DARK = "Dark mode and print styles";

/** One of `busyBoard`'s, waiting in Plan review: set back three days, it is stuck. */
const OLD = "Export the list as Markdown";

/** A trigger or step of an automation's flow, as its JSON has it. */
interface FlowNode {
  id: string;
  x: number;
  y: number;
  type: string;
  label?: string;
  cron?: string;
  command?: string;
  harness?: string;
  prompt?: string;
  title?: string;
  description?: string;
  labels?: string[];
}

test("workflow: one task from the backlog to done (recording)", async ({ browser }) => {
  const { page, api, dataDir, mark, poster, close } = await stage(browser, { record: "workflow" });
  const ex = await example(api);
  await busyBoard(api, ex);
  // A board with life in it: two builders at work, one plan waiting for days.
  await atWork(page, api, dataDir, ex, [CLEAR, FILTERS]);
  await waitedLong(dataDir, ex, OLD, 3);

  // The session panel as wide as it goes (it remembers what it was dragged to): the chat's code and
  // diffs wrapped in the default half.
  await page.goto(`/p/${ex.id}/board`);
  await page.evaluate(() => localStorage.setItem("stithy.panel.width", String(window.innerWidth - 420)));
  await page.reload();
  await expect(turn(page).getByRole("link", { name: FIX }).first()).toBeVisible();
  await beat(page, 600);
  mark();
  // Two seconds on the board before anything happens: whose turn, what is stuck, the agents at work.
  await beat(page, 2000);

  // Backlog → Planning: the planner starts.
  await press(page, turn(page).getByRole("link", { name: FIX }).first());
  await beat(page);
  await confirmIn(page, "Start planning");
  await beat(page, 1500);

  // The agent asks before it runs the tests.
  await openSession(page);
  await allow(page);
  await until(ex, FIX, "plan_review");
  await beat(page, 1200);

  // Plan review: read the plan, approve it (back to the task without a reload).
  await backToTask(page);
  await expect(page.getByRole("button", { name: "Approve plan" }).first()).toBeVisible();
  await beat(page, 2500);
  await confirmIn(page, "Approve plan");
  await beat(page, 1500);

  // Building: the agent at work in its chat.
  await openSession(page);
  await beat(page, 2000);
  const asked = page.getByRole("button", { name: ALLOW }).locator("visible=true").first();

  if (await asked.isVisible().catch(() => false)) await allow(page);
  await until(ex, FIX, "code_review");
  await beat(page, 1200);
  // Before it plays, the website shows this: the agent's work in colour, the code it read, its diff and
  // the tests passing, not an empty board.
  poster();
  await beat(page, 1500);

  // Code review: what changed, then accept.
  await backToTask(page);
  await press(page, page.getByRole("tab", { name: "Changes" }).first());
  await press(page, page.getByRole("button", { name: /todo\.js/ }).locator("visible=true").first());
  await beat(page, 3000);
  await confirmIn(page, "Accept");
  await until(ex, FIX, "done");
  await press(page, page.getByRole("tab", { name: "Overview" }).first());
  await beat(page, 3000);
  mark();
  await beat(page, 500);
  await close();
});

test("desktop stills", async ({ browser }) => {
  const { page, api, dataDir, close } = await stage(browser, { viewport: STILL });
  // A fresh example project: the recording's task is done.
  const old = await example(api);

  await api.call("DELETE", `/projects/${old.id}/tutorial`);
  const ex = await example(api);
  const task = async (title: string) => `/p/${ex.id}/tasks/${await ex.task(title)}`;

  // "Add a Clear done button" through to code review, with a line comment.
  await page.goto(await task(CLEAR));
  await confirmIn(page, "Start planning");
  await openSession(page);
  await through(page, ex, CLEAR, "plan_review");
  await page.goto(await task(CLEAR));
  await confirmIn(page, "Approve plan");
  await openSession(page);
  await through(page, ex, CLEAR, "code_review");

  await page.goto(await task(CLEAR));
  await page.getByRole("tab", { name: "Changes" }).first().click();
  await page.getByRole("button", { name: /\.(js|html|css)\b/ }).locator("visible=true").first().click();
  await page.locator('button[aria-label^="Select line"]').locator("visible=true").nth(6).click();
  await page.getByRole("button", { name: "Comment", exact: true }).click();
  await page.getByRole("textbox", { name: "Comment" }).fill("Hide the button while nothing is done.");
  await page.getByRole("button", { name: "Add comment" }).click();
  // A window as high as the text beside it on the website.
  await page.setViewportSize({ width: STILL.width, height: 580 });
  await still(page, "changes");
  await page.setViewportSize(STILL);
  await page.getByRole("tab", { name: "Overview" }).first().click();
  // A lower window, as high as the text beside it on the website.
  await page.setViewportSize({ width: STILL.width, height: 540 });
  await still(page, "task");
  await page.setViewportSize(STILL);

  // "Add filters" planned: its plan waits for review.
  await page.goto(await task(FILTERS));
  await confirmIn(page, "Start planning");
  await openSession(page);
  await through(page, ex, FILTERS, "plan_review");

  // "Fix the item counter" waits for an answer: "needs you".
  await page.goto(await task(FIX));
  await confirmIn(page, "Start planning");
  await openSession(page);
  await expect(page.getByRole("button", { name: ALLOW }).locator("visible=true").first()).toBeVisible({ timeout: 60_000 });
  await still(page, "session");
  await terminalSession(page, api, ex, FIX);
  // A window as high as the text beside it on the website.
  await page.setViewportSize({ width: STILL.width, height: 650 });
  await still(page, "terminal");
  await page.setViewportSize(STILL);

  await page.goto(`/p/${ex.id}/workflow`);
  // One column in words: its settings, beside the canvas.
  await page.getByTitle("State settings").filter({ hasText: /^Building/ }).click();
  await expect(page.getByRole("complementary", { name: "Settings" }).getByRole("list", { name: "Agents" })).toBeVisible();
  await still(page, "workflow");
  // Something for Health to show: two pieces of work sent back, one task
  // moved past the workflow's buttons (what "Move to" on its page does).
  await page.goto(await task(FILTERS));
  await sendBack(page, "Filter in todo.js, with a test, not in app.js.");
  await through(page, ex, FILTERS, "plan_review");
  await page.goto(await task(CLEAR));
  await sendBack(page, "Also hide the button while nothing is done.");
  await through(page, ex, CLEAR, "code_review");
  await api.call("POST", `/tasks/${await ex.task(DARK)}/move`, { state: "done" });
  // Workflow health's panel beside the canvas.
  await page.goto(`/p/${ex.id}/workflow?panel=workflow-health/health`);
  const aside = page.getByRole("complementary", { name: "Health" });
  const health = page.frameLocator('iframe[title="Health, a view of Workflow health"]');
  await expect(health.getByRole("list", { name: "Friction by column" })).toContainText("sent back by a person");
  // For a desktop, with the app around it, as the other pictures are.
  await page.setViewportSize({ width: STILL.width, height: 760 });
  await still(page, "health-app");
  // For a phone, the panel alone, as wide as it shows whole at a readable
  // size (the site doesn't cut this one), down to its Review button.
  await page.setViewportSize({ width: STILL.width, height: 1100 });
  await aside.evaluate((el) => {
    el.style.width = "480px";
    el.style.borderLeft = "0";
  });
  const box = (await aside.boundingBox())!;
  const end = (await health.getByRole("button", { name: "Review this workflow" }).boundingBox())!;
  const [x, y] = [Math.ceil(box.x), Math.ceil(box.y)];
  await still(page, "health", { x, y, width: Math.floor(box.x + box.width) - x, height: Math.ceil(end.y + end.height + 16) - y });
  await page.setViewportSize(STILL);
  // Back where it was, for the phone's board.
  await api.call("POST", `/tasks/${await ex.task(DARK)}/move`, { state: "backlog" });

  // A board in full swing; after Health, which would count these moves by hand as friction.
  await busyBoard(api, ex);
  await atWork(page, api, dataDir, ex, [DARK]);
  await waitedLong(dataDir, ex, OLD, 3);
  await page.goto(`/p/${ex.id}/board`);
  await expect(turn(page).getByRole("link", { name: FILTERS }).first()).toBeVisible();
  // A window high enough for Your turn, Stuck, the agents at work and Up next, not cut. The
  // board's other views at the same size: the site switches between them in one frame.
  await page.setViewportSize({ width: STILL.width, height: 960 });
  await still(page, "board");
  const views = page.getByRole("group", { name: "Board view" });
  await views.getByRole("button", { name: "Table" }).click();
  await expect(page.frameLocator('iframe[title="Table, a view of Table"]').getByText(OLD).first()).toBeVisible();
  await still(page, "table");
  // A view of one's own: the example Pulse, over two weeks of the project's history.
  await page.goto("/marketplace/all");
  await page.getByLabel("Plugin package").setInputFiles({ name: "pulse.stithy", mimeType: "application/octet-stream", buffer: pulse() });
  await page.getByRole("dialog", { name: "Allow Pulse?" }).getByRole("button", { name: "Allow and turn on" }).click();
  await expect(page.locator("body")).toContainText("● running");
  const undo = twoWeeks(dataDir, ex);
  await page.goto(`/p/${ex.id}/board`);
  await views.getByRole("button", { name: "Pulse" }).click();
  await expect(page.frameLocator('iframe[title="Pulse, a view of Pulse"]').getByRole("img", { name: /made and done per day/ })).toBeVisible();
  await still(page, "pulse");
  undo();
  await views.getByRole("button", { name: "Whose turn" }).click();
  await page.setViewportSize(STILL);


  // Automations, through its page's API; their runs act as the person, who lets them.
  await api.call("PUT", "/plugins/automations/delegation", { scopes: ["tasks.read", "tasks.write", "agents.start", "code.write"] });

  const automation = (name: string, nodes: FlowNode[]) =>
    api.call("POST", "/plugins/automations/call", {
      project: ex.id,
      view: "automations",
      name: "api",
      args: { method: "POST", path: `/projects/${ex.id}/automations`, body: { name, enabled: true, flow: { nodes, edges: nodes.slice(1).map((n, k) => ({ from: nodes[k]!.id, to: n.id, on: "done" })) } } },
    });

  await automation("Update dependencies", [
    { id: "trigger1", x: 0, y: 0, type: "schedule", cron: "0 6 * * 1-5" },
    { id: "step1", x: 300, y: 0, type: "create_task", title: "Update dependencies", description: "Update what is outdated, run the tests.", labels: ["chore"] },
  ]);
  await automation("Nightly checks", [
    { id: "trigger1", x: 0, y: 0, type: "schedule", cron: "30 2 * * *" },
    { id: "step1", x: 300, y: 0, type: "run_command", command: "node --test" },
  ]);
  // A flow: a webhook starts an agent, whose findings become a task.
  await automation("CI triage", [
    { id: "trigger1", x: 0, y: 0, type: "webhook" },
    { id: "step1", x: 300, y: 0, type: "start_session", label: "Look into it", harness: "claude", prompt: "CI failed; find out why: {{input}}" },
    { id: "step2", x: 600, y: 0, type: "create_task", label: "File the findings", title: "CI red: {{date}}", description: "{{output}}", labels: ["ci"] },
  ]);
  await page.goto(`/p/${ex.id}/views/automations/automations`);
  await expect(page.frameLocator('iframe[title="Automations, a view of Automations"]').getByRole("listitem", { name: "CI triage" })).toBeVisible();
  // A window as high as the text beside it on the website, not a strip cut from it.
  await page.setViewportSize({ width: STILL.width, height: 540 });
  await still(page, "automations");
  await page.setViewportSize(STILL);
  await close();
});

test("phone stills", async ({ browser }) => {
  const { page, api, close } = await stage(browser, { viewport: PHONE, phone: true });
  const ex = await example(api);

  await page.goto(`/p/${ex.id}/board`);
  await expect(turn(page).getByRole("list", { name: "Your turn" })).toBeVisible();
  await still(page, "phone-board");
  // One waiting task at a time.
  await turn(page).getByRole("button", { name: "Go through them" }).click();
  await expect(turn(page).getByRole("dialog", { name: "Your turn, one at a time" })).toContainText("1 of");
  await still(page, "phone-focus");
  await turn(page).getByRole("button", { name: "Close" }).click();

  // The agent on "Fix the item counter" asks.
  await page.goto(await sessionUrl(api, ex, FIX));
  await expect(page.getByRole("button", { name: ALLOW }).locator("visible=true").first()).toBeVisible();
  await still(page, "phone-question");
  await terminalSession(page, api, ex, FIX);
  await still(page, "phone-terminal");

  // The plan of "Add filters".
  await page.goto(`/p/${ex.id}/tasks/${await ex.task(FILTERS)}`);
  await expect(page.getByRole("button", { name: "Approve plan" }).locator("visible=true").first()).toBeVisible();
  await still(page, "phone-plan");

  // What Stithy told you, under More: the questions and the steps that wait.
  await page.goto(`/p/${ex.id}/board`);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("dialog", { name: "More" }).getByRole("button", { name: /Notifications/ }).click();
  await expect(page.getByRole("dialog", { name: "Notifications" }).getByRole("listitem").first()).toBeVisible();
  await still(page, "phone-inbox");
  await close();
});

// The README's picture: the board's and the phone's stills from above, in a window and a phone (media/readme.html),
// and the same at 1280 × 640 for links shared elsewhere (og.jpg: the website's and the repository's social preview).
test("readme picture", async ({ browser }) => {
  const work = mkdtempSync(join(tmpdir(), "stithy-readme-"));
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: 2 });

  const shoot = async (hash: string, name: string) => {
    await page.goto(`file://${join(dirname(fileURLToPath(import.meta.url)), "readme.html")}${hash}`);
    await page.evaluate(() => document.fonts.ready);
    await expect(page.locator("img")).toHaveCount(3);
    await page.waitForTimeout(300);
    await page.screenshot({ path: join(work, name) });
  };

  await shoot("", "readme.png");
  // Lossy: a lossless picture of this size would be half a megabyte on every visit to the repository.
  ffmpeg("-i", join(work, "readme.png"), "-c:v", "libwebp", "-quality", "88", join(OUT, "readme.webp"));
  await page.setViewportSize({ width: 1280, height: 640 });
  await shoot("#og", "og.png");
  // JPEG at 1280 × 640, which every site reads and GitHub asks for.
  ffmpeg("-i", join(work, "og.png"), "-vf", "scale=1280:640", "-q:v", "3", join(OUT, "og.jpg"));
  rmSync(work, { recursive: true, force: true });
  await page.close();
});
