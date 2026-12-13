import { Fragment, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import { useQuery } from "@tanstack/react-query";
import { ArrowUp } from "lucide-react";

import type { StoryEntry, WorkflowState } from "../../api";
import { PersonIcon } from "../../components/Avatar";
import { useMultiUser } from "../../system";
import { starterName, useActorName } from "../../models";
import { peopleQuery, sessionsQuery } from "../../queries";
import { displayName, fullName, usersQuery } from "../../users";

export type StoryFilter = "all" | "decisions" | "outputs";

const filters: { id: StoryFilter; label: string; hint: string }[] = [
  { id: "all", label: "Everything", hint: "Everything that happened" },
  { id: "decisions", label: "Decisions", hint: "What people did: moves, buttons pressed, answers, comments sent" },
  { id: "outputs", label: "Outputs", hint: "What agents and commands produced: documents, reviews, commits, logs, pictures and files" },
];

/** What the agents produced: documents, reviews, commits. */
const isOutput = (e: StoryEntry) =>
  e.kind === "document" || e.kind === "round" || e.kind === "commit" || e.kind === "output" || e.kind === "command";

/**
 * Whether opening the entry shows something of its own: a text, a document,
 * a review, an output, a commit, an agent's conversation. Moves, automations
 * run on arrival and edits without a text are quiet: a small line, not opened.
 */
export function entryOpens(e: StoryEntry): boolean {
  const { refs } = e;

  if (e.detail?.trim()) return true;

  if (refs.document || refs.round || refs.output || refs.commit || refs.session || refs.comments.length > 0) return true;

  return e.kind === "command" || e.kind === "tracker_comment" || e.kind === "note" || e.kind === "question";
}

/** An automation the workflow ran as a task arrived in a column. */
const ranOnArrival = (e: StoryEntry) => e.kind === "workflow" && !entryOpens(e) && e.title.startsWith("Ran “");

/** The colour of an entry's dot. */
export function entryColor(e: StoryEntry): string {
  if (e.kind === "failed") return "bg-danger";

  if (e.kind === "command") return e.refs.command === "failed" ? "bg-danger" : e.refs.command === "running" ? "bg-working" : "bg-done";

  if (e.kind === "round") return e.refs.verdict === "approved" ? "bg-done" : "bg-waiting";

  if (e.kind === "question" || e.kind === "gate") return "bg-waiting";

  if (e.kind === "tracker_comment") return "bg-muted";

  if (e.decision) return "bg-accent";

  if (e.kind === "commit" || e.kind === "document" || e.kind === "output") return "bg-done";

  return "bg-subtle";
}

/** A short label of what an entry links to, e.g. "plan v2" or a commit id. */
export function entryChip(e: StoryEntry): string | null {
  if (e.refs.document) return `${e.refs.document} v${e.refs.version}`;

  if (e.refs.commit) return e.refs.commit.slice(0, 7);

  return null;
}

/** "14:09" today, "Mon 14:09" this week, else the date. */
export function entryTime(at: number, seconds = false): string {
  const d = new Date(at * 1000);
  const now = new Date();
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", ...(seconds && { second: "2-digit" }) });

  if (d.toDateString() === now.toDateString()) return time;

  if (now.getTime() - d.getTime() < 6 * 86_400_000) return `${d.toLocaleDateString([], { weekday: "short" })} ${time}`;

  return d.toLocaleDateString([], { day: "numeric", month: "short" });
}

/** Who did it, for people: "you" for comments sent from this browser's user. */
export function useEntryActor(projectId: string) {
  const actorName = useActorName(projectId);
  const people = useQuery(peopleQuery(projectId)).data;

  return (e: StoryEntry) => {
    if (e.actor === "user:") return "you";
    // A tracker's commenter who is one of the project's people: by their name here.
    const person = e.kind === "tracker_comment" && e.refs.user ? people?.find((p) => p.id === e.refs.user) : undefined;

    if (person) return `${displayName(person)} on the issue`;

    return actorName(e.actor);
  };
}

/**
 * Who did it, as shown in the timeline: where several people sign in, a
 * person by their picture (named on hover); a started agent also with who
 * started it, or the automation that did and for whom.
 */
function useEntryBy(projectId: string) {
  const actor = useEntryActor(projectId);
  const several = useMultiUser();
  const users = useQuery({ ...usersQuery, enabled: several }).data;
  const sessions = useQuery(sessionsQuery(projectId)).data?.sessions;

  return (e: StoryEntry): ReactNode => {
    const text = actor(e);
    const person = several && e.actor.startsWith("user:") ? users?.find((u) => u.username === e.actor.slice(5)) : undefined;

    if (person) return <PersonIcon user={person} />;
    const session = e.kind === "session_started" && e.refs.session ? sessions?.find((x) => x.id === e.refs.session) : undefined;

    if (!session) return text;
    const automation = session.started_by?.startsWith("automation:") ? starterName(session.started_by) : null;
    const starter = several && session.user_id ? users?.find((u) => u.id === session.user_id) : undefined;

    return (
      <>
        {text}
        {automation && ` · ${automation}`}
        {starter && (
          <>
            {automation ? " for " : " · started by "}
            <PersonIcon user={starter} label={`${automation ? "For" : "Started by"} ${fullName(starter)}`} />
          </>
        )}
      </>
    );
  };
}

/**
 * The task's story: everything that happened, grouped by the state the task
 * was in, newest first, from today on top. New since the last visit is marked.
 */
export function Story({
  projectId,
  entries,
  states,
  currentState,
  lastSeen,
  selected,
  onSelect,
  className,
}: {
  projectId: string;
  entries: StoryEntry[];
  states: WorkflowState[];
  currentState: string;
  lastSeen: number | null;
  /** The selected entry's id, or null for the overview. */
  selected: string | null;
  onSelect: (id: string | null) => void;
  className?: string;
}) {
  const [filter, setFilter] = useState<StoryFilter>("all");
  const list = useRef<HTMLDivElement>(null);
  const actor = useEntryActor(projectId);
  const by = useEntryBy(projectId);

  // A state the workflow no longer has (it changed since): its id, readable.
  const stateName = (id: string | null) =>
    id ? (states.find((s) => s.id === id)?.name ?? id.replaceAll("_", " ")) : "Before";

  const shown = entries.filter((e) => filter === "all" || (filter === "decisions" ? e.decision : isOutput(e)));
  // Runs of entries in the same state, newest first: a state entered twice shows twice.
  const groups: { state: string | null; entries: StoryEntry[] }[] = [];

  for (const e of shown.toReversed()) {
    const last = groups.at(-1);

    if (last && last.state === e.state) last.entries.push(e);
    else groups.push({ state: e.state, entries: [e] });
  }

  // An automation run on arriving ("Ran “Arrival in Review”") goes under the move that started it,
  // indented and without its own time, rather than as a line of its own above it.
  const rows = groups.map((g) => {
    const out: { e: StoryEntry; nested: boolean }[] = [];

    for (let i = 0; i < g.entries.length; i++) {
      const e = g.entries[i]!;
      const before = g.entries[i + 1];

      if (before && ranOnArrival(e) && Math.abs(e.at - before.at) < 60) {
        out.push({ e: before, nested: false }, { e, nested: true });
        i++;
      } else out.push({ e, nested: false });
    }

    return out;
  });

  // One step of the timeline: a full row that opens, or a small line with nothing to open.
  const entryRow = (e: StoryEntry, nested: boolean) => {
    const chip = entryChip(e);
    // What others did: yours isn't news to you.
    const isNew = lastSeen !== null && e.at > lastSeen && !e.decision;

    // Nothing to open: a small line of its own, to read past.
    if (!entryOpens(e))
      return (
        <li key={e.id} title={`${e.title} · ${actor(e)}`} className="flex items-center gap-2.5 px-4 py-0.5 text-[12px] text-subtle">
          <span aria-hidden="true" className={clsx("flex w-2 shrink-0 justify-center", nested && "ml-3")}>
            {nested ? <span className="text-[11px] text-subtle/70">↳</span> : <span className={clsx("size-1.5 rounded-full opacity-70", entryColor(e))} />}
          </span>
          <span className="min-w-0 flex-1 truncate">
            {e.title}
            <span className="text-subtle/80"> · {by(e)}</span>
          </span>
        </li>
      );

    return (
      <li key={e.id}>
        <button
          type="button"
          aria-current={selected === e.id ? "true" : undefined}
          onClick={() => onSelect(e.id)}
          className={clsx(
            "flex w-full gap-2.5 px-4 py-1.5 text-left hover:bg-surface max-sm:min-h-11",
            selected === e.id && "bg-surface-2 shadow-[inset_2px_0_0_var(--color-accent)]",
          )}
        >
          <span aria-hidden="true" className={clsx("mt-1.5 size-2 shrink-0 rounded-full", entryColor(e))} />
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="line-clamp-3 text-[13px] break-words text-fg">
              {/* A tracker comment's first line: as text, without its markdown. */}
              {e.kind === "tracker_comment" ? e.title.replace(/\*\*|__|`|^#+ /g, "") : e.title}
              {isNew && (
                <span className="ml-1.5 rounded bg-accent-soft px-1 align-[1px] font-mono text-[10px] text-[#ffb98a]">
                  {/* Read apart from the title before it ("… 0 s, new"). */}
                  <span className="sr-only">, </span>new
                </span>
              )}
            </span>
            <span className="truncate text-[12px] text-subtle">
              {by(e)}
              {e.detail && e.kind !== "note" && e.kind !== "tracker_comment"
                ? ` · ${e.detail.replace(/\*\*|__|^#+ /gm, "")}`
                : ""}
            </span>
            {chip && (
              <span className="self-start rounded bg-accent-soft px-1.5 py-px font-mono text-[11px] text-[#ffb98a]">{chip}</span>
            )}
          </span>
        </button>
      </li>
    );
  };

  return (
    <nav aria-label="Timeline" className={clsx("flex min-h-0 flex-col", className)}>
      <div className="flex items-center gap-1 px-3 pt-3 pb-2">
        {/* On a phone the tab above says it already. */}
        <h2 className="mr-auto pl-1 font-mono text-[11px] font-medium tracking-[0.1em] text-subtle max-sm:sr-only">TIMELINE</h2>
        {filters.map((f) => (
          <button
            key={f.id}
            type="button"
            aria-pressed={filter === f.id}
            title={f.hint}
            onClick={() => {
              setFilter(f.id);
              // Another list: from its top.
              list.current?.scrollTo({ top: 0 });
            }}
            className={clsx(
              "min-h-7 rounded-md px-2 text-[12px] max-sm:min-h-10",
              filter === f.id ? "bg-surface-2 text-fg" : "text-subtle hover:text-fg",
            )}
          >
            {f.label}
          </button>
        ))}
      </div>
      <div ref={list} className="min-h-0 flex-1 overflow-auto pb-3">
        <button
          type="button"
          aria-current={selected === null ? "true" : undefined}
          onClick={() => onSelect(null)}
          className={clsx(
            "mb-1 flex w-full items-center gap-2.5 px-4 py-2 text-left hover:bg-surface max-sm:min-h-11",
            selected === null && "bg-surface-2 shadow-[inset_2px_0_0_var(--color-accent)]",
          )}
        >
          <span aria-hidden="true" className="size-2 shrink-0 animate-pulse rounded-full bg-waiting" />
          <span className="flex-1 text-[13px] text-fg">{stateName(currentState)}</span>
          <span className="shrink-0 font-mono text-[11px] text-waiting">now</span>
        </button>
        {groups.length === 0 && <p className="px-4 py-2 text-[13px] text-subtle">Nothing yet.</p>}
        {groups.map((g, i) => (
          <section key={i} aria-label={stateName(g.state)}>
            <h3 className="px-4 pt-3 pb-1 font-mono text-[11px] font-medium tracking-[0.08em] text-muted uppercase">
              {stateName(g.state)}
            </h3>
            <ol>
              {rows[i]!.map(({ e, nested }, j, all) => {
                // The time is a line under the steps it belongs to, where the next step's differs and at the
                // end of each column: one per run of steps, and every column says when.
                const time = entryTime(e.at);
                const next = all[j + 1];

                const stamp =
                  !next || (!next.nested && entryTime(next.e.at) !== time) ? (
                    <li title={`The steps above: ${time}`} className="flex items-center gap-1.5 px-4 pt-0.5 pb-2 font-mono text-[10.5px] text-subtle">
                      <ArrowUp size={10} aria-hidden="true" className="shrink-0" />
                      <span className="shrink-0">{time}</span>
                      <span aria-hidden="true" className="h-px flex-1 bg-line" />
                    </li>
                  ) : null;

                return <Fragment key={e.id}>{entryRow(e, nested)}{stamp}</Fragment>;
              })}
            </ol>
          </section>
        ))}
      </div>
    </nav>
  );
}
