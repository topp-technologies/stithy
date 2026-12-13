import type { ReactNode } from "react";

import type { HarnessInfo, TaskFact, TutorialFacts } from "../gen";

// The tutorial's items, in order: one task from start to done. Each item has screens: the
// tour opens a screen's page, lights up its element, and either waits for the
// user to do what it says (`until`) or moves on with Next.

export interface Ctx {
  projectId: string;
  facts: TutorialFacts;
  /** The current page's path. */
  path: string;
  harnesses: HarnessInfo[];
  /** A phone-sized screen: no top bar, buttons at the bottom, the rest under More. */
  phone: boolean;
}

export interface Screen {
  /** The page it's on; the tour goes there when the screen opens. */
  route?: (c: Ctx) => string | null;
  /** The element to light up. */
  target?: () => Element | null;
  /** What else the card keeps clear of: what the text talks about next to the target. */
  avoid?: () => Element | null;
  /** Where to find it when it isn't on screen (narrow layouts, menus). */
  where?: string;
  body: (c: Ctx) => ReactNode;
  /** For an action: what to do, in a few words (phones show only this, until expanded). */
  short?: string | ((c: Ctx) => string);
  /** The agent is doing it, not the user: the tour says it waits for the agent. */
  agent?: boolean;
  /** An action: the tour waits until this holds, then moves on. */
  until?: (c: Ctx) => boolean;
  /** What the screen before set up is gone (a reload, say): back to it. */
  undone?: (c: Ctx) => boolean;
}

export interface Item {
  id: string;
  title: string;
  screens: Screen[];
}

const TITLES = {
  counter: "Fix the item counter",
  filters: "Add filters: All, Active, Done",
  clear: "Add a Clear done button",
};

export function task(c: Ctx, which: keyof typeof TITLES): TaskFact | undefined {
  return c.facts.tasks.find((t) => t.title === TITLES[which]);
}

const state = (c: Ctx, which: keyof typeof TITLES) =>
  task(c, which)?.state ?? "";

/** On screen, and not part of the tutorial itself: its own text names what it points at. */
export const usable = (el: Element) =>
  el.getClientRects().length > 0 && !el.closest("[data-tutorial]");

/** An element that is usable as a target. */
export function shown(el: Element | null | undefined): Element | null {
  return el && usable(el) ? el : null;
}

export const byLabel = (label: string) => () =>
  shown([...document.querySelectorAll(`[aria-label="${label}"]`)].find(usable));

/** The first element matching `selector` that is on screen and whose text is `text`. */
export const byText = (selector: string, text: string | RegExp) => () =>
  shown(
    [...document.querySelectorAll(selector)].find(
      (el) =>
        usable(el) &&
        (text instanceof RegExp ? text.test(el.textContent?.trim() ?? "") : el.textContent?.trim() === text),
    ),
  );

export const button = (text: string | RegExp) =>
  byText("button, a[role=button]", text);

/** A task's card on the board, or its title anywhere. */
/**
 * A task's card, or the board view showing it: a view is a plugin's sealed
 * frame, which the tour can't look into (the step's text names the task).
 */
export const card = (which: keyof typeof TITLES) => () =>
  shown(
    [...document.querySelectorAll("main a, main [role=button], main li")].find(
      (el) => usable(el) && el.textContent?.includes(TITLES[which]),
    ),
  ) ?? shown(document.querySelector('main iframe[title$=", a view of Whose turn"], main iframe[title$=", a view of Table"]'));

export const board = (c: Ctx) => `/p/${c.projectId}/board`;

export const taskPage = (which: keyof typeof TITLES) => (c: Ctx) => {
  const t = task(c, which);

  return t ? `/p/${c.projectId}/tasks/${t.id}` : board(c);
};

const sessionOf = (which: keyof typeof TITLES) => (c: Ctx) => {
  const s = task(c, which)?.session;

  return s ? `/p/${c.projectId}/sessions/${s}` : taskPage(which)(c);
};

export const q = (text: string) => <span className="text-fg">“{text}”</span>;

/** The line number button of the diff line that says `text` (else the first one). */
const lineWith = (text: string) => () => {
  const lines = [
    ...document.querySelectorAll('button[aria-label^="Select line"]'),
  ].filter(usable);

  return (
    lines.find((b) =>
      b.parentElement?.parentElement?.textContent?.includes(text),
    ) ??
    lines[0] ??
    null
  );
};

const counterIs = (c: Ctx, ...states: string[]) =>
  states.includes(state(c, "counter"));

/** The timeline column, or its tab where the page is narrow. */
const timeline = () =>
  byLabel("Timeline")() ?? byText("[role=tab]", "Timeline")();

export const items: Item[] = [
  {
    id: "board",
    title: "The example project",
    screens: [
      {
        route: board,
        target: card("counter"),
        body: () => (
          <>
            This is your example project: a small to-do web app with a bug, and
            four tasks up next on its board. The board says whose turn it is:
            what waits for you, what the agents do, what comes next. Each task
            goes through the project's workflow (plan, build, review, done) and
            carries everything about it: its agents, plan, changes, comments
            and logs.
          </>
        ),
      },
    ],
  },
  {
    id: "open-task",
    title: "Open a task",
    screens: [
      {
        route: board,
        target: card("counter"),
        body: () => (
          <>
            Open {q(TITLES.counter)}. The app's counter also counts the items
            that are done.
          </>
        ),
        short: "Open “Fix the item counter”",
        until: (c) =>
          !!task(c, "counter") &&
          c.path.endsWith(`/tasks/${task(c, "counter")!.id}`),
      },
    ],
  },
  {
    id: "start",
    title: "Start planning",
    screens: [
      {
        route: taskPage("counter"),
        target: button("Start planning"),
        body: (c) => (
          <>
            Agents work through the workflow's buttons
            {c.phone ? ", at the bottom of a task" : ""}. {q("Start planning")}{" "}
            gives the task its own worktree and starts an agent that plans
            before it changes anything, so you agree on the approach before any
            code is written. Here it's the demo agent: free, and made for these
            tasks. Buttons that start agents ask you to confirm first.
          </>
        ),
        short: "Press “Start planning”, then confirm",
        // The planner starts once the task is in Planning.
        until: (c) =>
          !counterIs(c, "", "backlog") && !!task(c, "counter")?.session,
      },
    ],
  },
  {
    id: "watch",
    title: "Watch the agent",
    screens: [
      {
        route: sessionOf("counter"),
        target: byLabel("Conversation"),
        body: () => (
          <>
            This is the agent's session, a chat: what it says and which tools
            it uses, as it happens. It will ask before it runs a command. You
            can write to it here too. It keeps running when you close the
            browser.
          </>
        ),
      },
    ],
  },
  {
    id: "permission",
    title: "Answer the agent",
    screens: [
      {
        route: sessionOf("counter"),
        target: () => button("Allow")() ?? byLabel("Conversation")(),
        // The whole question, Reject included.
        avoid: () => button("Allow")()?.parentElement?.parentElement ?? null,
        body: () => (
          <>
            The agent wants to run the tests. {q("Allow")} lets it; you can
            also answer from the agent counter, or from a notification on your
            phone, so an agent never sits waiting while you're away from the
            desk. A session can also run as the agent's own terminal UI,
            which you can attach to over SSH: pick{" "}
            <span className="text-fg">Terminal</span> when you start one.
          </>
        ),
        short: "Allow the agent to run the tests",
        until: (c) => !counterIs(c, "", "backlog", "planning"),
      },
    ],
  },
  {
    id: "plan",
    title: "Approve the plan",
    screens: [
      {
        route: taskPage("counter"),
        target: button("Approve plan"),
        body: () => (
          <>
            The agent saved its plan on the task: it's on the task's overview.
            Happy with it? {q("Approve plan")}: the agent builds it.{" "}
            {q("Request changes")} would send the plan back with your feedback,
            which is cheaper than undoing code built on a wrong idea.
          </>
        ),
        short: "Read the plan, then “Approve plan” and confirm",
        until: (c) => counterIs(c, "building", "code_review", "done"),
      },
    ],
  },
  {
    id: "build",
    title: "The agent builds it",
    screens: [
      {
        route: taskPage("counter"),
        target: timeline,
        body: () => (
          <>
            The agent changes the code and runs the tests. The task moves to
            Code review when it's done, in a few seconds; its timeline shows
            each step.
          </>
        ),
        short: "The agent builds it…",
        agent: true,
        until: (c) => counterIs(c, "code_review", "done"),
      },
    ],
  },
  {
    id: "changes",
    title: "Review the changes",
    screens: [
      {
        route: taskPage("counter"),
        target: byText("[role=tab]", "Changes"),
        body: () => (
          <>
            Built. Open the task's <span className="text-fg">Changes</span>:
            what the agent changed, file by file.
          </>
        ),
        short: "Open the Changes tab",
        until: (c) =>
          c.facts.user_comments > 0 ||
          !!document.querySelector('[aria-label="Changed files"]'),
      },
      {
        target: button(/todo\.js/),
        body: () => (
          <>
            Open <span className="text-fg">todo.js</span>.
          </>
        ),
        short: "Open todo.js",
        until: (c) => c.facts.user_comments > 0 || !!lineWith("countLabel")(),
      },
      {
        target: lineWith("countLabel"),
        // The line's code, not only its number.
        avoid: () =>
          lineWith("countLabel")()?.parentElement?.parentElement ?? null,
        body: (c) => (
          <>
            You can comment on any line for the agent, like in a code review.{" "}
            {c.phone ? "Tap" : "Click"} the line number in front of{" "}
            <span className="font-mono text-fg">
              export function countLabel(n)
            </span>
            , the function that writes "1 item left".
          </>
        ),
        short: (c) =>
          `${c.phone ? "Tap" : "Click"} the line number of countLabel(n)`,
        until: (c) => c.facts.user_comments > 0 || !!button("Comment")(),
      },
      {
        target: () => button("Comment")() ?? byLabel("Comment")(),
        // The composer once it's open (its Cancel too), else the row the button is in.
        avoid: () =>
          shown([...document.querySelectorAll("form")].find((f) => usable(f) && f.querySelector("textarea"))) ??
          (button("Comment")() ?? byLabel("Comment")())?.parentElement ??
          null,
        body: () => (
          <>
            {q("Comment")}, and write{" "}
            {q("Say ‘All done!’ when nothing is left")}. Comments stay with
            their code, even when it changes later.
          </>
        ),
        short: "Comment: “Say ‘All done!’ when nothing is left”",
        until: (c) => c.facts.user_comments > 0,
        // No line picked any more (the page was reloaded): pick it again.
        undone: (c) =>
          c.facts.user_comments === 0 &&
          !button("Comment")() &&
          !byLabel("Comment")() &&
          ![...document.querySelectorAll("form")].some((f) => usable(f) && f.querySelector("textarea")),
      },
    ],
  },
  {
    id: "feedback",
    title: "Send it back",
    screens: [
      {
        route: taskPage("counter"),
        target: () =>
          button(/^Send \d+ comments?$/)() ?? byText("[role=tab]", "Changes")(),
        body: () => (
          <>
            Your comment waits as a draft, so you can collect several first.{" "}
            {q("Send 1 comment")}, above the changes, hands them to the agent in
            one go, and it changes the code again.
          </>
        ),
        short: "Press “Send 1 comment”",
        until: (c) => c.facts.comments_sent > 0,
      },
      {
        body: () => (
          <>
            The agent works on your comment; the comment says when the code
            under it has changed.
          </>
        ),
        short: "The agent changes it…",
        agent: true,
        until: (c) => c.facts.comments_changed > 0,
      },
    ],
  },
  {
    id: "accept",
    title: "Finish the task",
    screens: [
      {
        route: taskPage("counter"),
        target: button("Accept"),
        body: () => (
          <>
            Happy with it? {q("Accept")} (and confirm) moves the task to Done.
            Its branch is yours to merge: the Code page shows it.
          </>
        ),
        short: "Press “Accept”, then confirm",
        until: (c) => counterIs(c, "done"),
      },
    ],
  },
  {
    id: "pill",
    title: "Agents at a glance",
    screens: [
      {
        target: () =>
          shown(
            [...document.querySelectorAll('[aria-label^="Agents:"]')].find(
              usable,
            ),
          ),
        body: (c) => (
          <>
            {c.phone ? "This counter" : "This pill"} counts your agents across
            all projects: who's working, and who's waiting for you. Tap it for
            the list, and to answer them right there.
          </>
        ),
        short: (c) => (c.phone ? "Tap the counter" : "Click the pill"),
        // Opening the list is doing the step.
        until: () => !!shown(document.querySelector('[role="dialog"][aria-label="Agents"]')),
      },
    ],
  },
];

/** Whether an item is done: seen happening, ticked off, or, for actions, true now. */
export function isDone(
  item: Item,
  c: Ctx | null,
  seen: string[],
  ticked: string[],
): boolean {
  if (seen.includes(item.id) || ticked.includes(item.id)) return true;
  const last = item.screens[item.screens.length - 1];

  return !!c && !!last?.until && last.until(c);
}
