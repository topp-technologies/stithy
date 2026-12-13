import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { useRouter, useRouterState } from "@tanstack/react-router";
import clsx from "clsx";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  GraduationCap,
  ListChecks,
  Pause,
  Play,
  X,
} from "lucide-react";

import { sessionQuery } from "../auth";
import { DOCS_URL } from "../system";
import { harnessesQuery } from "../queries";
import { Button, ErrorText } from "../components/ui";
import { isDone, items, type Ctx, type Item } from "./steps";
import {
  useDeleteExample,
  useStartTutorial,
  useTutorialState,
  type TutorialState,
} from "./state";

const FINISHED = "finished";

/** In `seen`: the user has folded the card once. */
const LEARNED_FOLD = "fold";

/** In `ticked`: a page of the docs the user has opened from the overview. */
const READ = "read:";

/** What the tour leaves out, as pages of the docs to read on. */
const READ_ON: { page: string; title: string; about: string }[] = [
  {
    page: "features",
    title: "Everything Stithy does",
    about: "Agents without a task, search, worktrees, imports, pull requests, your phone, usage.",
  },
  {
    page: "workflows",
    title: "Workflows",
    about: "Make the board yours: review loops, your own commands, schedules, more boards.",
  },
  {
    page: "library",
    title: "Agents",
    about: "Ready-made agents with their own instructions, like a read-only reviewer.",
  },
  {
    page: "sandbox",
    title: "The sandbox",
    about: "What an agent can reach on your machine.",
  },
  {
    page: "team",
    title: "Working as a team",
    about: "People, members, assignees, budgets, shared workflows, automations.",
  },
  {
    page: "deploy",
    title: "Running it on a server",
    about: "Install, update and back up Stithy.",
  },
];

interface Tutorial {
  state: TutorialState | null;
  /** Running, but the user is in another project. */
  elsewhere: boolean;
  /** Items done, of all. */
  done: number;
  total: number;
  /** Starts the tutorial, or resumes it. */
  start: () => void;
  starting: boolean;
  startError: Error | null;
  resume: () => void;
  openOverview: () => void;
}

const TutorialContext = createContext<Tutorial | null>(null);

/** What a way into the tutorial says: start it, go on with it, or look at it again once finished. */
export function tutorialLabel(t: Tutorial, fresh = "Start the tutorial"): string {
  if (!t.state) return fresh;

  return t.state.item === FINISHED ? "Open the tutorial" : "Resume the tutorial";
}

export function useTutorial(): Tutorial | null {
  return useContext(TutorialContext);
}

/** Runs the tour: its state, the spotlight and card, the overview. */
export function TutorialProvider({ children }: { children: ReactNode }) {
  const { state, loading, facts, lost, save, update } = useTutorialState();
  const startTutorial = useStartTutorial();
  const restartExample = useDeleteExample();
  const harnesses = useQuery(harnessesQuery);
  // The tour makes a project of its own, which only admins may add: members aren't offered it.
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const path = useRouterState({ select: (s) => s.location.pathname });
  const href = useRouterState({ select: (s) => s.location.href });
  const router = useRouter();
  const [overview, setOverview] = useState(false);
  const running = !!state && !state.paused && !lost;

  // In another project the tour waits as the pill instead of covering that project's pages.
  const elsewhere =
    running &&
    /^\/p\/[^/]+/.test(path) &&
    !path.startsWith(`/p/${state.project_id}`);

  const shown = running && !elsewhere;

  // Elements come and go and DOM-only actions (the terminal opened, the
  // search used) send no events: look again a few times a second.
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => setTick((t) => t + 1), 400);

    return () => clearInterval(timer);
  }, [running]);

  const ctx: Ctx | null =
    state && facts
      ? {
          projectId: state.project_id,
          facts,
          path,
          harnesses: harnesses.data ?? [],
          phone: window.innerWidth < 640,
        }
      : null;

  const done = (item: Item) =>
    state ? isDone(item, ctx, state.seen, state.ticked) : false;

  const doneCount = items.filter(done).length;

  // Ticked off by hand, not done.
  const skippedCount = items.filter(
    (i) =>
      state?.ticked.includes(i.id) && !(ctx && isDone(i, ctx, state.seen, [])),
  ).length;

  // While one of the app's dialogs, menus or dropdowns is open the user is
  // doing something, and it opens next to what the tour points at: stay out of the way.
  const dialogOpen =
    running &&
    [
      ...document.querySelectorAll(
        '[role=dialog]:not([aria-label="Tutorial overview"]), [role=menu], [role=listbox]',
      ),
    ].some((el) => el.getClientRects().length > 0);

  const index = items.findIndex((i) => i.id === state?.item);
  const item = index >= 0 ? items[index] : null;

  const screenIndex = item
    ? Math.min(state?.screen ?? 0, item.screens.length - 1)
    : 0;

  const screen = item?.screens[screenIndex] ?? null;

  // On phones the card starts open. The first step it would cover the page
  // for, its task is to fold it; from then on steps you act on stay one line
  // (unfolded again with a tap), as the user last left them.
  const foldable = window.innerWidth < 640 && !!screen?.until;
  const compact = foldable && !!state?.folded;

  const mustFold =
    foldable && !state?.folded && !state?.seen.includes(LEARNED_FOLD);

  const fold = (folded: boolean) =>
    update((s) => ({
      folded,
      seen:
        folded && !s.seen.includes(LEARNED_FOLD)
          ? [...s.seen, LEARNED_FOLD]
          : s.seen,
    }));

  /** The first item after `from` that isn't done, then from the top (after a jump ahead), or the end. */
  const nextUndone = useCallback(
    (from: number, seen: string[], ticked: string[]) =>
      [...items.slice(from + 1), ...items.slice(0, Math.max(from, 0))].find(
        (i) => !isDone(i, ctx, seen, ticked),
      )?.id ?? FINISHED,
    [ctx],
  );

  const next = useCallback(() => {
    if (!state || !item) return;

    if (screenIndex < item.screens.length - 1) {
      update({ screen: screenIndex + 1 });

      return;
    }

    update((s) => {
      const seen = s.seen.includes(item.id) ? s.seen : [...s.seen, item.id];

      return { seen, item: nextUndone(index, seen, s.ticked), screen: 0 };
    });
  }, [state, item, screenIndex, index, update, nextUndone]);

  const back = () => {
    if (!state) return;

    if (screenIndex > 0) return update({ screen: screenIndex - 1 });
    const at = state.item === FINISHED ? items.length : index;
    const previous = items[at - 1];

    if (previous)
      update({ item: previous.id, screen: previous.screens.length - 1 });
  };

  const skip = () => {
    if (!state || !item) return;
    update((s) => {
      const ticked = s.ticked.includes(item.id)
        ? s.ticked
        : [...s.ticked, item.id];

      return { ticked, item: nextUndone(index, s.seen, ticked), screen: 0 };
    });
  };

  // An action done: move on by itself.
  const reached = running && !!ctx && !!screen?.until && screen.until(ctx);
  useEffect(() => {
    if (reached) next();
  }, [reached, next]);

  // What the screen before set up is gone: back to it, once that has held a moment (not mid-click).
  const undone = running && !!ctx && screenIndex > 0 && !!screen?.undone && screen.undone(ctx);
  useEffect(() => {
    if (!undone) return;
    const timer = window.setTimeout(() => update({ screen: screenIndex - 1 }), 1500);

    return () => window.clearTimeout(timer);
  }, [undone, screenIndex, update]);

  // A screen opens on its page: the tour goes there when it moves on to it
  // or is resumed, retrying until it got there once (then the user may look
  // elsewhere). A page opened by a link or a reload stays where it is, and
  // the tour never leads away from unsaved changes.
  const arrived = useRef<string | null>(null);
  const loaded = useRef(false);
  const screenKey = `${state?.item}:${screenIndex}`;
  useEffect(() => {
    // A tour running when the page opened stays on this page; one started here goes to its first page.
    if (!loading && !loaded.current) {
      loaded.current = true;

      if (state) arrived.current = screenKey;
    }
  }, [loading, state, screenKey]);
  useEffect(() => {
    if (!shown || !screen?.route || !ctx || arrived.current === screenKey)
      return;
    const to = screen.route(ctx);
    // A route with a query (a task's view) has to match it too.
    const here = to?.includes("?") ? href.split("#")[0] : path;

    if (!to || to.split("#")[0] === here) {
      arrived.current = screenKey;

      return;
    }

    if (!document.querySelector("[data-unsaved]")) router.history.push(to);
  });

  // Held back by unsaved changes on this page: say so.
  const heldBack =
    shown &&
    !!screen?.route &&
    !!ctx &&
    arrived.current !== screenKey &&
    !!document.querySelector("[data-unsaved]");

  // The step's page, when the user is somewhere else (after a reload, say).
  const stepTo = screen?.route && ctx ? screen.route(ctx) : null;

  const elsewhereTo =
    stepTo && stepTo.split(/[?#]/)[0] !== path ? stepTo : null;

  const tutorial: Tutorial = {
    state,
    elsewhere,
    done: doneCount,
    total: items.length,
    start: () => {
      if (state && !lost) {
        arrived.current = null;
        update({
          paused: false,
          item:
            state.item === FINISHED
              ? nextUndone(-1, state.seen, state.ticked)
              : state.item,
        });

        return;
      }

      startTutorial.mutate(undefined, {
        onSuccess: (project) => router.history.push(`/p/${project.id}/board`),
      });
    },
    starting: startTutorial.isPending,
    startError: startTutorial.error,
    resume: () => {
      arrived.current = null;

      if (state?.paused) update({ paused: false });

      // From another project: back to where the tour is.
      if (elsewhere && state)
        router.history.push(
          (ctx && screen?.route?.(ctx)) || `/p/${state.project_id}/board`,
        );
    },
    openOverview: () => setOverview(true),
  };

  return (
    <TutorialContext.Provider value={admin ? tutorial : null}>
      {children}
      {shown && state.item === FINISHED && (
        <div data-tutorial className="fixed z-50" style={placement(null, 200)}>
          <Card
            title="That's the tour"
            step="Done"
            pausable={false}
            onClose={() => update({ paused: true })}
            actions={
              <>
                <Button onClick={() => setOverview(true)}>
                  <ListChecks size={14} aria-hidden="true" /> Overview
                </Button>
                <Button
                  variant="primary"
                  onClick={() => update({ paused: true })}
                >
                  Close
                </Button>
              </>
            }
          >
            {skippedCount > 0
              ? `You skipped ${skippedCount === 1 ? "one item" : `${skippedCount} items`}: the overview lists them, to come back to. `
              : "That's a task from start to done. "}
            The overview says what to read next. Keep the example project to
            try things out, or delete it from the overview. The account menu
            (More, on a phone) brings the tour back.
          </Card>
        </div>
      )}
      {shown && !dialogOpen && item && screen && ctx && (
        <Spotlight
          step={screenKey}
          wantsTarget={!!screen.target}
          target={screen.target?.() ?? null}
          // Held back by unsaved changes: keep clear of their Save and Discard.
          avoid={
            heldBack
              ? (document.querySelector("[data-unsaved]")?.parentElement ??
                null)
              : (screen.avoid?.() ?? null)
          }
          dim={!screen.until}
          // Folded on a phone: at the top (a task's buttons are at the bottom), unless what it points at is there.
          top={compact}
        >
          {(found, atTop) =>
            compact ? (
              <Strip
                atTop={atTop}
                title={item.title}
                step={`${index + 1}/${items.length}`}
                action={
                  heldBack
                    ? "Save or discard this page's changes first"
                    : ((screen.short instanceof Function
                        ? screen.short(ctx)
                        : screen.short) ?? item.title)
                }
                agent={!!screen.agent}
                onExpand={() => fold(false)}
                onGoThere={!found && elsewhereTo ? () => router.history.push(elsewhereTo) : undefined}
                onOverview={() => setOverview(true)}
                onPause={() => update({ paused: true })}
              />
            ) : (
              <Card
                title={item.title}
                step={`${index + 1} of ${items.length}`}
                onClose={() => update({ paused: true })}
                actions={
                  <>
                    <Button
                      variant="ghost"
                      onClick={back}
                      disabled={index === 0 && screenIndex === 0}
                      aria-label="Back"
                      title="Back"
                    >
                      <ChevronLeft size={15} aria-hidden="true" />
                    </Button>
                    <Button
                      variant="ghost"
                      onClick={() => setOverview(true)}
                      aria-label="Overview"
                      title="Overview"
                    >
                      <ListChecks size={15} aria-hidden="true" />
                    </Button>
                    {foldable && (
                      <Button
                        variant="ghost"
                        onClick={() => fold(true)}
                        aria-label="Fold the tutorial"
                        title="Fold it to one line"
                        className={clsx(
                          mustFold && "animate-pulse ring-2 ring-accent",
                        )}
                      >
                        {/* Folds towards the edge it sits at. */}
                        {atTop ? (
                          <ChevronUp size={15} aria-hidden="true" />
                        ) : (
                          <ChevronDown size={15} aria-hidden="true" />
                        )}
                      </Button>
                    )}
                    <span className="flex-1" />
                    {mustFold ? null : screen.until ? (
                      <Button onClick={skip}>Skip</Button>
                    ) : (
                      <Button variant="primary" onClick={next}>
                        Next <ChevronRight size={15} aria-hidden="true" />
                      </Button>
                    )}
                  </>
                }
              >
                {heldBack && (
                  <p
                    role="status"
                    className="mb-2 rounded-md bg-waiting-soft px-2.5 py-1.5 text-[12.5px] text-waiting"
                  >
                    Save or discard the changes on this page first; then the
                    tour goes on.
                  </p>
                )}
                {mustFold ? (
                  <>
                    This card covers part of the page. Fold it with the
                    highlighted arrow below: it stays one line saying what to do
                    next, and a tap opens it again.
                  </>
                ) : (
                  screen.body(ctx)
                )}
                {!mustFold && !found && screen.where && (
                  <p className="mt-2 text-[12.5px] text-subtle">
                    {screen.where}
                  </p>
                )}
                {!mustFold && !found && elsewhereTo && (
                  <p className="mt-2">
                    <Button onClick={() => router.history.push(elsewhereTo)}>
                      Go there
                    </Button>
                  </p>
                )}
                {screen.until && (
                  <p className="mt-3 flex items-center gap-2 text-[12.5px] text-subtle">
                    <span
                      className="size-1.5 animate-pulse rounded-full bg-accent"
                      aria-hidden="true"
                    />
                    {mustFold
                      ? "Waiting for you to fold it"
                      : screen.agent
                        ? "Waiting for the agent"
                        : "Waiting for you to do it"}
                  </p>
                )}
              </Card>
            )
          }
        </Spotlight>
      )}
      {overview && state && (
        <Overview
          state={state}
          ctx={ctx}
          lost={lost}
          onJump={(id) => {
            arrived.current = null;
            update({ item: id, screen: 0, paused: false });
            setOverview(false);
          }}
          onTick={(id, on) =>
            update({
              ticked: on
                ? [...state.ticked, id]
                : state.ticked.filter((t) => t !== id),
            })
          }
          onRestart={() => {
            // The tour's task is done in the old project: a fresh one, so it can be done again.
            restartExample.mutate(state.project_id, {
              onSuccess: () => {
                arrived.current = null;
                setOverview(false);
                startTutorial.mutate(undefined, {
                  onSuccess: (project) => router.history.push(`/p/${project.id}/board`),
                });
              },
            });
          }}
          restarting={restartExample.isPending || startTutorial.isPending}
          onEnd={() => {
            save(null);
            setOverview(false);
          }}
          onClose={() => setOverview(false)}
        />
      )}
    </TutorialContext.Provider>
  );
}

/** Dims the page around `target`, and places the card next to it without covering it. */
/** `dim`: darken the rest of the page; steps you act on only ring the element, so the page stays readable. */
function Spotlight({
  step,
  wantsTarget,
  target,
  avoid,
  dim,
  top,
  children,
}: {
  /** `item:screen`, and whether it points at something and found it: for the tests that keep the tutorial in step with the UI. */
  step: string;
  wantsTarget: boolean;
  target: Element | null;
  /** What else the card must not cover (what the step's text talks about). */
  avoid: Element | null;
  dim: boolean;
  /** On phones, rather at the top: a one-line strip shouldn't cover where you type. */
  top: boolean;
  /** `atTop`: the card sits at the top of the screen (phones). */
  children: (found: boolean, atTop: boolean) => ReactNode;
}) {
  // A target scrolled out of view (far down a list): brought in once per step and
  // target (a step's target can change, from a tab to what it opens).
  const scrolled = useRef<{ step: string; target: Element } | null>(null);
  useEffect(() => {
    if (
      !target ||
      (scrolled.current?.step === step && scrolled.current.target === target)
    )
      return;
    scrolled.current = { step, target };
    const r = target.getBoundingClientRect();

    // Off screen, or partly.
    if (r.top < 0 || r.bottom > window.innerHeight)
      target.scrollIntoView({ block: "center" });
  }, [target, step]);
  const rect = target?.getBoundingClientRect() ?? null;
  const card = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(220);
  useLayoutEffect(() => {
    const el = card.current;

    if (!el) return;
    const observer = new ResizeObserver(() => setHeight(el.offsetHeight));
    observer.observe(el);

    return () => observer.disconnect();
  }, []);
  const pad = 6;

  // A plugin's view (the board's) is a sealed frame as large as the page: the card goes in a corner of it, as with nothing to point at.
  const place = placement(target instanceof HTMLIFrameElement ? null : rect, height, top, avoid?.getBoundingClientRect() ?? null);

  const atTop =
    place.top !== undefined &&
    place.bottom === undefined &&
    window.innerWidth < 640;

  // Folded at the top of a phone, the strip is the first row: the page
  // starts below it (see AppShell), so it covers no header and no heading.
  const stripAtTop = top && atTop;

  useLayoutEffect(() => {
    if (!stripAtTop) return;
    const root = document.documentElement;
    root.style.setProperty(
      "--tutorial-strip",
      `calc(max(12px, env(safe-area-inset-top, 0px)) + ${height}px + 8px)`,
    );

    return () => {
      root.style.removeProperty("--tutorial-strip");
    };
  }, [stripAtTop, height]);

  return (
    <>
      {rect && (
        <div
          aria-hidden="true"
          data-testid="tutorial-spotlight"
          data-tutorial
          className="pointer-events-none fixed z-40 rounded-[10px] ring-2 ring-accent transition-all duration-200"
          style={{
            left: rect.left - pad,
            top: rect.top - pad,
            width: rect.width + pad * 2,
            height: rect.height + pad * 2,
            boxShadow: dim
              ? "0 0 0 9999px rgb(8 7 6 / 0.5)"
              : "0 0 0 4px rgb(255 122 47 / 0.25)",
          }}
        />
      )}
      <div
        ref={card}
        data-tutorial
        data-step={step}
        data-target={wantsTarget ? (rect ? "found" : "missing") : "none"}
        className="fixed z-50"
        style={place}
      >
        {children(!!rect, atTop)}
      </div>
    </>
  );
}

type Box = { left: number; top: number; width: number; height: number };

/** What the card shouldn't hide: what one clicks or types into, and the terminal. */
const KEEP_CLEAR = "button, a[href], input, textarea, select, [role='tab'], .xterm";

const overlap = (a: Box, b: Box) =>
  Math.max(0, Math.min(a.left + a.width, b.left + b.width) - Math.max(a.left, b.left)) *
  Math.max(0, Math.min(a.top + a.height, b.top + b.height) - Math.max(a.top, b.top));

/** How much of the page's controls a card at `box` would cover. */
function covered(box: Box, controls: Box[]): number {
  return controls.reduce((sum, c) => sum + overlap(box, c), 0);
}

function controlsOnPage(): Box[] {
  return [...document.querySelectorAll(KEEP_CLEAR)].flatMap((el) => {
    const r = el.getBoundingClientRect();

    return el.closest("[data-tutorial]") || r.width === 0 || r.height === 0 ? [] : [r];
  });
}

/**
 * Where the card goes: next to the target, never over it, and over as little
 * of what the step talks about (`avoid`) and of the page's controls as can be.
 */
function placement(
  rect: DOMRect | null,
  height: number,
  top = false,
  avoid: DOMRect | null = null,
): CSSProperties {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const gap = 16;
  const controls = rect || avoid ? controlsOnPage() : [];

  // The target first, then what the step talks about, then any control.
  const cost = (box: Box) =>
    (rect ? overlap(box, rect) * 100 : 0) + (avoid && avoid.width > 0 ? overlap(box, avoid) * 10 : 0) + covered(box, controls);

  if (vw < 640) {
    // A sheet above the tab bar or at the top, wherever it hides less.
    const atTop = {
      left: gap,
      right: gap,
      top: "max(12px, env(safe-area-inset-top, 0px))",
    };

    const atBottom = {
      left: gap,
      right: gap,
      bottom: "calc(64px + env(safe-area-inset-bottom, 0px))",
    };

    const width = vw - 2 * gap;
    const topCost = cost({ left: gap, top: 12, width, height });
    const bottomCost = cost({ left: gap, top: vh - 64 - height, width, height });

    // Folded, the strip rather goes at the top (where one doesn't type).
    if (top) return topCost <= bottomCost ? atTop : atBottom;

    return bottomCost <= topCost ? atBottom : atTop;
  }

  const width = Math.min(360, vw - 2 * gap);

  if (!rect) return { right: 24, bottom: 24, width };
  const clampX = (x: number) => Math.max(gap, Math.min(x, vw - width - gap));
  const clampY = (y: number) => Math.max(gap, Math.min(y, vh - height - gap));

  // Beside the target first; the screen's corners when that hides more.
  const beside: { left: number; top: number }[] = [
    { left: rect.right + gap, top: clampY(rect.top) },
    { left: clampX(rect.left), top: rect.bottom + gap },
    { left: clampX(rect.left), top: rect.top - gap - height },
    { left: rect.left - gap - width, top: clampY(rect.top) },
  ];

  const corners = [
    { left: vw - width - gap, top: vh - height - gap },
    { left: gap, top: vh - height - gap },
    { left: vw - width - gap, top: gap },
    { left: gap, top: gap },
  ];

  const onScreen = (c: { left: number; top: number }) =>
    c.left >= gap && c.top >= gap && c.left + width <= vw - gap && c.top + height <= vh - gap;

  // A corner far from the target counts as covering one more button.
  const AWAY = 3000;

  const options = [...beside.flatMap((c) => (onScreen(c) ? [{ c, cost: cost({ ...c, width, height }) }] : [])), ...corners.map((c) => ({ c, cost: cost({ ...c, width, height }) + AWAY }))];
  const best = options.reduce((a, b) => (b.cost < a.cost ? b : a));

  return { ...best.c, width };
}

/** A step to act on, as one line on a phone. */
function Strip({
  atTop,
  agent,
  title,
  step,
  action,
  onExpand,
  onOverview,
  onPause,
  onGoThere,
}: {
  /** The step's page, when the user is elsewhere and its target isn't here. */
  onGoThere?: () => void;
  atTop: boolean;
  /** The agent is at work, not the user. */
  agent: boolean;
  title: string;
  step: string;
  action: string;
  onExpand: () => void;
  onOverview: () => void;
  onPause: () => void;
}) {
  return (
    <section
      role="region"
      aria-label="Tutorial"
      className="flex items-center gap-1 rounded-xl border border-line-strong bg-panel py-1.5 pr-1 pl-3 shadow-2xl"
    >
      <button
        type="button"
        onClick={onExpand}
        className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
      >
        <span
          className="size-1.5 shrink-0 animate-pulse rounded-full bg-accent"
          aria-hidden="true"
        />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-mono text-[10.5px] tracking-[0.08em] text-subtle uppercase">
            {step} · {title}
          </span>
          <span className="block truncate text-[13.5px] text-fg">{action}</span>
          <span className="sr-only">
            {agent ? "Waiting for the agent." : "Waiting for you to do it."}{" "}
            Show the whole step.
          </span>
        </span>
        {/* Opens away from the edge it sits at. */}
        {atTop ? (
          <ChevronDown
            size={16}
            aria-hidden="true"
            className="shrink-0 text-muted"
          />
        ) : (
          <ChevronUp
            size={16}
            aria-hidden="true"
            className="shrink-0 text-muted"
          />
        )}
      </button>
      {onGoThere && (
        <button
          type="button"
          onClick={onGoThere}
          className="shrink-0 rounded-md border border-line-strong px-2 py-1 text-[12px] text-fg-2 hover:text-fg"
        >
          Go there
        </button>
      )}
      <button
        type="button"
        onClick={onOverview}
        aria-label="Overview"
        className="rounded-md p-2 text-muted hover:text-fg"
      >
        <ListChecks size={15} aria-hidden="true" />
      </button>
      <button
        type="button"
        onClick={onPause}
        aria-label="Pause the tutorial"
        className="rounded-md p-2 text-muted hover:text-fg"
      >
        <Pause size={15} aria-hidden="true" />
      </button>
    </section>
  );
}

function Card({
  title,
  step,
  children,
  actions,
  onClose,
  pausable = true,
}: {
  title: string;
  step: string;
  children: ReactNode;
  actions: ReactNode;
  onClose: () => void;
  /** Off at the end, where Close does it. */
  pausable?: boolean;
}) {
  useEffect(() => {
    // Before the page's own handlers (capture): Escape that closes one of its dialogs leaves the tour be.
    const esc = (e: KeyboardEvent) =>
      e.key === "Escape" &&
      !document.querySelector("[role=dialog], [role=menu], [role=listbox]") &&
      onClose();

    document.addEventListener("keydown", esc, true);

    return () => document.removeEventListener("keydown", esc, true);
  }, [onClose]);

  return (
    <section
      role="region"
      aria-label="Tutorial"
      className="flex flex-col gap-2 rounded-xl border border-line-strong bg-panel p-4 shadow-2xl"
    >
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <p className="font-mono text-[11px] tracking-[0.08em] text-subtle uppercase">
            {step}
          </p>
          <h2 className="mt-0.5 font-semibold text-fg">{title}</h2>
        </div>
        {pausable && (
          <button
            type="button"
            onClick={onClose}
            aria-label="Pause the tutorial"
            title="Pause: resume it any time from the top bar"
            className="flex items-center gap-1 rounded-md px-1.5 py-1 text-[12px] text-muted hover:bg-surface-2 hover:text-fg"
          >
            <Pause size={14} aria-hidden="true" /> Pause
          </button>
        )}
      </div>
      <div className="text-[13.5px] leading-relaxed text-fg-2">{children}</div>
      <div className="mt-1 flex items-center gap-1">{actions}</div>
    </section>
  );
}

function Overview({
  state,
  ctx,
  lost,
  onJump,
  onTick,
  onRestart,
  restarting,
  onEnd,
  onClose,
}: {
  state: TutorialState;
  ctx: Ctx | null;
  lost: boolean;
  onJump: (id: string) => void;
  onTick: (id: string, on: boolean) => void;
  onRestart: () => void;
  /** The old example project is being replaced. */
  restarting: boolean;
  onEnd: () => void;
  onClose: () => void;
}) {
  const remove = useDeleteExample();
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("keydown", esc);

    return () => document.removeEventListener("keydown", esc);
  }, [onClose]);
  const [confirm, setConfirm] = useState(false);

  const all = useMemo(
    () =>
      items.map((i) => ({
        item: i,
        done: isDone(i, ctx, state.seen, state.ticked),
      })),
    [ctx, state],
  );

  const count = all.filter((x) => x.done).length;

  const skipped = all.filter(
    (x) =>
      x.done &&
      state.ticked.includes(x.item.id) &&
      !isDone(x.item, ctx, state.seen, []),
  ).length;

  // The current item in view (far down on a phone).
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current
      ?.querySelector("[aria-current]")
      ?.scrollIntoView({ block: "center" });
  }, []);

  return (
    <div
      className="fixed inset-0 z-50 flex justify-end bg-black/40"
      onClick={onClose}
    >
      <aside
        data-tutorial
        role="dialog"
        aria-label="Tutorial overview"
        onClick={(e) => e.stopPropagation()}
        className="flex h-full w-full flex-col border-l border-line-strong bg-panel sm:w-[400px]"
      >
        <header className="flex items-center gap-3 border-b border-line px-4 py-3 pt-[max(12px,env(safe-area-inset-top))]">
          <GraduationCap size={18} aria-hidden="true" className="text-accent" />
          <div className="min-w-0 flex-1">
            <h2 className="font-semibold">Tutorial</h2>
            <p className="text-[12px] text-subtle">
              {count - skipped} of {items.length} done
              {skipped > 0 && `, ${skipped} skipped`}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            className="rounded-md p-1.5 text-muted hover:bg-surface-2"
          >
            <X size={16} aria-hidden="true" />
          </button>
        </header>
        <div className="h-1 bg-surface-2">
          <div
            className="h-full bg-accent transition-all"
            style={{ width: `${(count / items.length) * 100}%` }}
          />
        </div>
        <div ref={list} className="min-h-0 flex-1 overflow-auto px-4 py-3">
          {lost && (
            <p
              role="alert"
              className="mb-3 rounded-lg border border-[#5a3418] bg-[#33230f] px-3 py-2 text-[13px] text-[#ffd58a]"
            >
              The example project is gone. End the tutorial and start it again
              for a new one.
            </p>
          )}
          <ul className="flex flex-col">
            {all.map(({ item, done }) => {
              const byHand = state.ticked.includes(item.id);
              // Done by doing it stays done; ticked off by hand can be unticked.
              const fixed = done && !byHand;

              return (
                <li
                  key={item.id}
                  aria-current={
                    state.item === item.id ? "step" : undefined
                  }
                  className={clsx(
                    "flex items-center gap-3 rounded-md px-2 py-1.5",
                    state.item === item.id && "bg-accent-soft",
                  )}
                >
                  <TickBox
                    checked={done}
                    disabled={fixed}
                    onTick={(on) => onTick(item.id, on)}
                    label={`${item.title}: done`}
                    className="size-4"
                  />
                  <button
                    type="button"
                    onClick={() => onJump(item.id)}
                    className={clsx(
                      "min-w-0 flex-1 truncate text-left text-[13.5px] hover:text-fg",
                      done
                        ? "text-subtle line-through decoration-line-strong"
                        : "text-fg-2",
                    )}
                  >
                    {item.title}
                  </button>
                  {byHand && (
                    <span className="text-[11px] text-subtle">
                      skipped
                    </span>
                  )}
                </li>
              );
            })}
          </ul>
          <section aria-label="Read on" className="mt-5 mb-2">
            <h3 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle uppercase">
              Read on
            </h3>
            <p className="mt-0.5 mb-2 text-[12.5px] text-subtle">
              The tour is one task from start to done. The rest is in the docs.
            </p>
            <ul className="flex flex-col">
              {READ_ON.map((doc) => {
                const read = state.ticked.includes(READ + doc.page);

                return (
                  <li key={doc.page} className="flex items-start gap-3 px-2 py-1.5">
                    <TickBox
                      checked={read}
                      onTick={(on) => onTick(READ + doc.page, on)}
                      label={`${doc.title}: read`}
                      className="mt-0.5 size-4"
                    />
                    <span className="min-w-0 flex-1">
                      <a
                        href={`${DOCS_URL}/${doc.page}`}
                        target="_blank"
                        rel="noreferrer"
                        onClick={() => onTick(READ + doc.page, true)}
                        className="text-[13.5px] text-fg-2 underline decoration-line-strong underline-offset-2 hover:text-fg"
                      >
                        {doc.title}
                      </a>
                      <span className="block text-[12.5px] text-subtle">{doc.about}</span>
                    </span>
                  </li>
                );
              })}
            </ul>
          </section>
        </div>
        <footer className="flex flex-col gap-2 border-t border-line px-4 py-3 pb-[max(12px,env(safe-area-inset-bottom))]">
          <ErrorText error={remove.error} />
          {confirm ? (
            <div className="flex flex-col gap-2">
              <p className="text-[13px] text-fg-2">
                Delete the example project, stop its agents and remove its
                folder? This ends the tutorial.
              </p>
              <div className="flex gap-2">
                <Button
                  variant="danger"
                  disabled={remove.isPending}
                  onClick={() =>
                    remove.mutate(state.project_id, { onSuccess: onClose })
                  }
                >
                  Delete it
                </Button>
                <Button onClick={() => setConfirm(false)}>Keep it</Button>
              </div>
            </div>
          ) : (
            <div className="flex flex-wrap gap-2">
              <Button onClick={onRestart} disabled={lost || restarting} title="Starts over with a fresh example project">
                {restarting ? "Restarting…" : "Restart"}
              </Button>
              <Button onClick={onEnd}>End tutorial</Button>
              <span className="flex-1" />
              {!lost && (
                <Button variant="danger" onClick={() => setConfirm(true)}>
                  Delete example project
                </Button>
              )}
            </div>
          )}
        </footer>
      </aside>
    </div>
  );
}

/** "Tutorial 5/23 · Resume", while the tutorial is paused. */
/** `compact`: the phone's tab bar, only the cap and the count. */
export function TutorialPill({
  className,
  compact,
}: {
  className?: string;
  compact?: boolean;
}) {
  const t = useTutorial();

  if (
    !t?.state ||
    !(t.state.paused || t.elsewhere) ||
    t.state.item === FINISHED
  )
    return null;
  const label = `${t.elsewhere ? "Back to" : "Resume"} the tutorial (${t.done} of ${t.total} done)`;

  if (compact)
    return (
      <button
        type="button"
        data-tutorial
        onClick={t.resume}
        aria-label={label}
        title={label}
        className={clsx(
          "flex h-10 items-center gap-1.5 rounded-full border border-line bg-surface px-2.5 text-subtle",
          className,
        )}
      >
        <GraduationCap size={16} aria-hidden="true" className="text-accent" />
        <span className="font-mono text-[11px]">
          {t.done}/{t.total}
        </span>
      </button>
    );

  return (
    <span
      data-tutorial
      className={clsx(
        "flex shrink-0 items-center rounded-full border border-line bg-surface text-[12.5px] whitespace-nowrap",
        className,
      )}
    >
      <button
        type="button"
        onClick={t.resume}
        aria-label={label}
        className="flex h-8 items-center gap-2 rounded-l-full pr-2 pl-3 text-fg-2 hover:text-fg"
      >
        <GraduationCap size={15} aria-hidden="true" className="text-accent" />
        <span className="font-mono text-[11.5px] text-subtle">
          {t.done}/{t.total}
        </span>
        <Play size={12} aria-hidden="true" />
        <span className="max-2xl:sr-only">
          {t.elsewhere ? "Back to it" : "Resume"}
        </span>
      </button>
      <button
        type="button"
        onClick={t.openOverview}
        aria-label="Tutorial overview"
        title="Overview"
        className="flex h-8 items-center rounded-r-full border-l border-line px-2 text-muted hover:text-fg"
      >
        <ListChecks size={14} aria-hidden="true" />
      </button>
    </span>
  );
}

/**
 * A tick the tutorial's state holds. It shows the click at once: the state
 * reaches React a moment later, and a controlled box would spring back to
 * the old value until then.
 */
function TickBox({
  checked,
  disabled,
  onTick,
  label,
  className,
}: {
  checked: boolean;
  disabled?: boolean;
  onTick: (on: boolean) => void;
  label: string;
  className?: string;
}) {
  const [clicked, setClicked] = useState<boolean | null>(null);
  // Once the state agrees (or changes otherwise), it leads again.
  useEffect(() => setClicked(null), [checked]);

  return (
    <input
      type="checkbox"
      checked={clicked ?? checked}
      disabled={disabled}
      onChange={(e) => {
        setClicked(e.target.checked);
        onTick(e.target.checked);
      }}
      aria-label={label}
      className={clsx("shrink-0 accent-[var(--color-accent)]", className)}
    />
  );
}
