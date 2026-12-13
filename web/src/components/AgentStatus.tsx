import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";

import { busySubagents, isAssistant, statusNote, shownState, waitingOnLabel } from "../agents";
import type { ActiveAgent, SessionState } from "../api";
import { shortModelName } from "../models";
import { sessionQuery } from "../auth";
import { useMultiUser } from "../system";
import { agentsQuery } from "../queries";
import { AppLink } from "./AppLink";
import { PermissionButtons, asksPermission } from "./PermissionButtons";
import { StateDot, stateLabel } from "./StateDot";
import { timeAgo } from "./ui";

type Group = "waiting" | "working" | "idle" | "theirs";

const groupOf = (state: SessionState): Group =>
  state === "waiting" ? "waiting" : state === "idle" || state === "exited" ? "idle" : "working";

/** Running agents of every project, by what they need: the user, nothing yet, or new work. */
export function useAgentGroups() {
  const agents = useQuery(agentsQuery);
  const me = useQuery(sessionQuery).data?.user.id;
  const all = agents.data ?? [];
  const subruns = all.flatMap((a) => a.subagents);

  // `theirs`: waiting on a task assigned to someone else, who is told; not counted as needing you.
  const groups: Record<Group, { agent: ActiveAgent; state: SessionState; busy: number }[]> = {
    waiting: [],
    working: [],
    idle: [],
    theirs: [],
  };

  for (const a of all) {
    const busy = busySubagents(a.id, all, subruns);
    // A question it asked on its task waits for an answer, as a prompt in its terminal does.
    const state = a.task?.asks ? "waiting" : shownState(a.state, busy);
    const assignee = a.task?.assignee_id;
    const group = groupOf(state);

    // An assistant (the board's, a task's chat) is a conversation, not an agent at work: it counts only when it waits for you.
    if (a.role === "assistant" && group !== "waiting") continue;
    groups[group === "waiting" && assignee && assignee !== me ? "theirs" : group].push({ agent: a, state, busy });
  }

  for (const list of Object.values(groups)) list.sort((x, y) => y.agent.updated_at - x.agent.updated_at);

  return groups;
}

const anvil =
  '<rect width="64" height="64" rx="14" fill="#14120f"/><path transform="translate(6 6)" d="M6 18h34l6-6v10l-8 4v4h-8l4 12H16l4-12h-8L6 22z" fill="#ff7a2f"/>';

const icon = (dot: boolean) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">${anvil}${
      dot ? '<circle cx="50" cy="14" r="12" fill="#ff7a2f" stroke="#14120f" stroke-width="5"/>' : ""
    }</svg>`,
  )}`;

/**
 * "(2) Stithy" and an ember dot on the tab icon while agents wait for the
 * user, so a background tab shows it.
 */
export function useWaitingTitle() {
  const waiting = useAgentGroups().waiting.length;
  useEffect(() => {
    document.title = waiting > 0 ? `(${waiting}) Stithy` : "Stithy";
    const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');

    if (link) link.href = waiting > 0 ? icon(true) : "/icon.svg";
  }, [waiting]);
}

/**
 * The agent counts of all projects, always in the top bar: "2 need you" in
 * ember when anything waits, then working and idle. Opens the list of agents.
 */
export function AgentStatus({ compact = false }: { compact?: boolean }) {
  const groups = useAgentGroups();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const { waiting, working, idle } = groups;

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);

    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  // With several people it counts everyone's agents in your projects, not only yours.
  const team = useMultiUser();
  const label = `${team ? "Agents in your projects" : "Agents"}: ${waiting.length} need you, ${working.length} working, ${idle.length} idle`;

  return (
    <div ref={root} className="relative shrink-0">
      <button
        type="button"
        aria-label={label}
        title={label}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen((v) => !v)}
        className={clsx(
          "flex h-9 items-stretch overflow-hidden rounded-full border text-[12px] whitespace-nowrap max-sm:h-10",
          waiting.length ? "border-[#5a3418] bg-[#211a12]" : "border-line-strong bg-surface",
        )}
      >
        {waiting.length > 0 && (
          <span className="flex items-center gap-1.5 bg-accent px-3 text-[13px] font-bold text-on-accent">
            <span className="size-2 rounded-full bg-on-accent" aria-hidden="true" />
            {waiting.length}
            {!compact && <span className="max-xl:hidden"> need you</span>}
          </span>
        )}
        <span className="flex items-center gap-1.5 pr-2 pl-3 font-mono text-fg">
          <span className="size-[7px] rounded-full bg-working" aria-hidden="true" />
          {working.length}
          {!compact && <span className="max-xl:hidden">working</span>}
        </span>
        {!compact && (
          <span className="flex items-center gap-1.5 pr-3 pl-1 font-mono text-muted max-xl:hidden">
            <span className="size-[7px] rounded-full border-[1.5px] border-subtle" aria-hidden="true" />
            {idle.length} idle
          </span>
        )}
        {compact && <span className="pr-1" />}
      </button>
      {open && (
        <>
          {/* On phones the list is a sheet over a dimmed page. */}
          {/* Inside `root`, so the outside-click check skips it: a tap on it closes the sheet itself. */}
          <div aria-hidden="true" data-testid="agents-backdrop" onClick={() => setOpen(false)} className="fixed inset-0 z-30 bg-black/60 sm:hidden" />
          <AgentList groups={groups} onClose={() => setOpen(false)} />
        </>
      )}
    </div>
  );
}

function AgentList({ groups, onClose }: { groups: ReturnType<typeof useAgentGroups>; onClose: () => void }) {
  const [showIdle, setShowIdle] = useState(false);
  const empty = !groups.waiting.length && !groups.working.length && !groups.idle.length && !groups.theirs.length;

  return (
    <section
      role="dialog"
      aria-label="Agents"
      className={clsx(
        "z-40 flex flex-col overflow-hidden border border-line-strong bg-panel shadow-[0_24px_48px_-16px_#000c]",
        "absolute top-full right-0 mt-2 max-h-[min(70vh,640px)] w-[440px] rounded-xl",
        "max-sm:fixed max-sm:inset-x-0 max-sm:top-auto max-sm:bottom-0 max-sm:mt-0 max-sm:max-h-[80vh] max-sm:w-auto max-sm:rounded-t-2xl max-sm:rounded-b-none max-sm:pb-[env(safe-area-inset-bottom)]",
      )}
    >
      <div className="flex items-center gap-2 border-b border-line px-4 py-3">
        <h2 className="flex-1 font-semibold">Agents in your projects</h2>
        <AppLink app="sessions" onClick={onClose} className="min-h-8 rounded-md px-2 py-1 text-[13px] text-accent hover:underline">
          Open Agents →
        </AppLink>
        <button type="button" onClick={onClose} className="min-h-8 rounded-md px-2 text-[13px] text-muted hover:text-fg sm:hidden">
          Close
        </button>
      </div>
      <div className="min-h-0 overflow-auto pb-2">
        {empty && <p className="px-4 py-6 text-center text-subtle">No agents are running.</p>}
        {groups.waiting.length > 0 && (
          <Section title={`NEEDS YOU · ${groups.waiting.length}`} className="text-[#ffb98a]">
            {groups.waiting.map((g) => (
              <Row key={g.agent.id} {...g} onClose={onClose} urgent />
            ))}
          </Section>
        )}
        {groups.theirs.length > 0 && (
          <Section title={`WAITS FOR OTHERS · ${groups.theirs.length}`} className="text-muted">
            {groups.theirs.map((g) => (
              <Row key={g.agent.id} {...g} onClose={onClose} />
            ))}
          </Section>
        )}
        {groups.working.length > 0 && (
          <Section title={`WORKING · ${groups.working.length}`} className="text-working">
            {groups.working.map((g) => (
              <Row key={g.agent.id} {...g} onClose={onClose} />
            ))}
          </Section>
        )}
        {groups.idle.length > 0 &&
          (showIdle ? (
            <Section title={`IDLE · ${groups.idle.length}`} className="text-muted">
              {groups.idle.map((g) => (
                <Row key={g.agent.id} {...g} onClose={onClose} />
              ))}
            </Section>
          ) : (
            <button
              type="button"
              onClick={() => setShowIdle(true)}
              className="mt-1 min-h-10 w-full border-t border-line px-4 text-left font-mono text-[12px] text-muted hover:text-fg"
            >
              ○ {groups.idle.length} idle — show
            </button>
          ))}
      </div>
    </section>
  );
}

function Section({ title, className, children }: { title: string; className: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col px-2 pt-3">
      <h3 className={clsx("px-2 pb-1.5 font-mono text-[11px] font-medium tracking-[0.1em]", className)}>{title}</h3>
      <ul className="flex flex-col gap-1">{children}</ul>
    </section>
  );
}

function Row({
  agent: a,
  state,
  busy,
  urgent = false,
  onClose,
}: {
  agent: ActiveAgent;
  state: SessionState;
  busy: number;
  urgent?: boolean;
  onClose: () => void;
}) {
  const activity = a.task?.asks
    ? "Asks a question on its task"
    : a.state === "idle" && busy > 0
      ? waitingOnLabel(busy)
      : (statusNote(a) ?? a.activity ?? stateLabel[state]);

  return (
    <li
      className={clsx(
        "relative flex min-h-11 items-center gap-3 rounded-lg px-2.5 py-2 hover:bg-surface-2",
        urgent && "border border-[#5a3418] bg-[#2a1d12] hover:bg-[#33230f]",
      )}
    >
      <StateDot state={state} />
      {/* The link covers the row; the action button sits above it. */}
      <Link
        {...(isAssistant(a)
          ? { to: "/p/$projectId/assistant", params: { projectId: a.project_id } }
          : { to: "/p/$projectId/sessions/$sessionId", params: { projectId: a.project_id, sessionId: a.id } })}
        onClick={onClose}
        className="flex min-w-0 flex-1 flex-col outline-none after:absolute after:inset-0 after:rounded-lg focus-visible:after:outline-2 focus-visible:after:outline-accent"
      >
        <span className="truncate font-medium text-fg">
          {a.task && <span className="mr-1.5 font-mono text-[12px] text-subtle">#{a.task.number}</span>}
          {a.task?.title ?? a.title}
        </span>
        {/* What it waits on is what one decides on (a command to allow): two lines of it, all of it on hover. */}
        <span title={activity ?? undefined} className={clsx("font-mono text-[11px]", urgent ? "line-clamp-2 text-[#cfa98a] [overflow-wrap:anywhere]" : "truncate text-subtle")}>
          {a.project_name} · {activity}
        </span>
      </Link>
      {urgent && asksPermission(a) ? (
        <PermissionButtons session={a} compact />
      ) : urgent && a.task?.asks ? (
        <Link
          to="/p/$projectId/tasks/$taskId"
          params={{ projectId: a.project_id, taskId: a.task.id }}
          onClick={onClose}
          className="relative z-10 flex min-h-8 shrink-0 items-center rounded-md bg-accent px-3 text-[13px] font-bold text-on-accent hover:brightness-110"
        >
          Answer
        </Link>
      ) : urgent ? (
        <Link
          to="/p/$projectId/sessions/$sessionId"
          params={{ projectId: a.project_id, sessionId: a.id }}
          search={{ view: "terminal" }}
          onClick={onClose}
          className="relative z-10 flex min-h-8 shrink-0 items-center rounded-md bg-accent px-3 text-[13px] font-bold text-on-accent hover:brightness-110"
        >
          Answer
        </Link>
      ) : (
        <span className="shrink-0 font-mono text-[11px] text-subtle">
          {a.model ? shortModelName(a.model) : a.harness} · {timeAgo(a.updated_at)}
        </span>
      )}
    </li>
  );
}
