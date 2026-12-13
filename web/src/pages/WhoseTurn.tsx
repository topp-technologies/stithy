import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronDown, ChevronRight, Layers } from "lucide-react";

import type { Board, Task, TaskButton } from "../api";
import { sessionQuery } from "../auth";
import { AssigneeBadge, usePeople } from "../components/Assignee";
import { ButtonDialog } from "../components/ButtonDialog";
import { ActionErrorDialog } from "../components/Refusal";
import { LabelList } from "../components/Labels";
import { Progress } from "../components/Progress";
import { WorkflowTag } from "../components/WorkflowTag";
import { LinkBadges } from "../components/Links";
import { takesWorkOn, useNothingChanged } from "../components/TaskCommits";
import { timeAgo } from "../components/ui";
import { useKeptScroll } from "../keptScroll";
import { harnessAndModel } from "../models";
import { sessionsQuery, useMoveTask, usePressButton } from "../queries";
import { byOrder, placeOf, startButton, whereOf, type Placed } from "../turn";
import { useBacklogPage } from "../views";
import { taskWorkflow } from "../workflows";
import { FocusQueue } from "./FocusQueue";

/** The sections of the board's home, from the tasks shown (workflow and "Mine" filters applied). */
export function usePlaced(projectId: string, board: Board, shown: (t: Task) => boolean) {
  const sessions = useQuery(sessionsQuery(projectId)).data?.sessions ?? [];
  const me = useQuery(sessionQuery).data?.user.id;

  return useMemo(() => {
    const all = board.tasks.filter(shown).map((t) => placeOf(board, t, sessions, me));
    const of = (place: Placed["place"]) => all.filter((p) => p.place === place);
    const oldest = (a: Placed, b: Placed) => a.task.state_entered_at - b.task.state_entered_at;

    return {
      all,
      yours: of("yours").sort(oldest),
      stuck: of("stuck").sort(oldest),
      working: of("working"),
      theirs: of("theirs").sort(oldest),
      next: of("next").sort((a, b) => byOrder(a.task, b.task)),
      done: of("done").sort((a, b) => b.task.state_entered_at - a.task.state_entered_at),
    };
  }, [board, sessions, me, shown]);
}

/** Presses a task's button from the board: at once, or through its dialog when it asks for input or runs steps. */
export function usePress() {
  const run = usePressButton();
  const [pending, setPending] = useState<{ task: Task; button: TaskButton } | null>(null);

  const press = (task: Task, button: TaskButton) => {
    if (button.input || button.steps.length > 0) setPending({ task, button });
    else run.mutate({ taskId: task.id, button: button.id });
  };

  // A press from a card has no place of its own to say what went wrong: a sheet says it (gates that refused, with Move anyway).
  const dialog = (
    <>
      <ButtonDialog taskId={pending?.task.id ?? ""} button={pending?.button ?? null} onClose={() => setPending(null)} />
      <ActionErrorDialog
        error={run.error}
        busy={run.isPending}
        onForce={() => run.variables && run.mutate({ ...run.variables, past_gates: true })}
        onClose={() => run.reset()}
      />
    </>
  );

  return { press, busy: run.isPending, error: run.error, dialog };
}

/**
 * The board's home: what waits for you across all of the project's workflows, what is stuck,
 * what agents do, what comes next and what got done.
 */
export function WhoseTurn({ projectId, board, shown }: { projectId: string; board: Board; shown: (t: Task) => boolean }) {
  const placed = usePlaced(projectId, board, shown);
  const backlog = useBacklogPage(projectId);
  const { press, busy, dialog } = usePress();
  const [focus, setFocus] = useState(false);
  const now = Date.now() / 1000;
  const today = placed.done.filter((p) => now - p.task.state_entered_at < 86_400).length;
  const week = placed.done.filter((p) => now - p.task.state_entered_at < 7 * 86_400).length;
  const queue = [...placed.yours, ...placed.stuck.filter((p) => p.turn)];
  // Where it was scrolled to comes back after a task was opened and closed.
  const scroll = useKeptScroll<HTMLDivElement>(`${projectId}:turn`);

  // Laid out by its own width, not the window's: the assistant beside it takes half.
  return (
    <div ref={scroll} className="@container/board relative flex min-h-0 flex-1 flex-col overflow-auto px-3 pt-3 pb-6 sm:px-5">
      <div className="mx-auto flex w-full max-w-6xl flex-col gap-6">
        <Section
          title="Your turn"
          count={placed.yours.length}
          note="oldest first"
          tone="text-waiting"
          empty="Nothing waits for you."
          action={
            queue.length > 0 && (
              <button
                type="button"
                onClick={() => setFocus(true)}
                className="ml-auto flex min-h-9 items-center gap-1.5 rounded-lg border border-line-strong px-3 text-[13px] text-fg hover:border-fg-2"
              >
                <Layers size={14} aria-hidden="true" /> Go through them
              </button>
            )
          }
        >
          <ul aria-label="Your turn" className="grid gap-3 @3xl/board:grid-cols-2 @5xl/board:grid-cols-3">
            {placed.yours.map((p) => (
              <TurnCard key={p.task.id} placed={p} board={board} projectId={projectId} press={press} busy={busy} />
            ))}
          </ul>
        </Section>

        {placed.stuck.length > 0 && (
          <Section title="Stuck" count={placed.stuck.length} note="an agent quiet for 15 min or failed, or a turn waiting 2 days" tone="text-[#ff8a80]" empty="">
            <ul aria-label="Stuck" className="grid gap-3 @3xl/board:grid-cols-2 @5xl/board:grid-cols-3">
              {placed.stuck.map((p) => (
                <TurnCard key={p.task.id} placed={p} board={board} projectId={projectId} press={press} busy={busy} />
              ))}
            </ul>
          </Section>
        )}

        {placed.theirs.length > 0 && (
          <Section title="Someone else's turn" count={placed.theirs.length} empty="" fold>
            <Rows label="Someone else's turn" items={placed.theirs} board={board} projectId={projectId} />
          </Section>
        )}

        <div className="grid gap-6 @3xl/board:grid-cols-[2fr_1fr]">
          <Section title="Agents working" count={placed.working.length} tone="text-[#7ed59b]" empty="No agent is at work." fold>
            <Rows label="Agents working" items={placed.working} board={board} projectId={projectId} />
          </Section>

          <Section
            title="Up next"
            count={placed.next.length}
            note="in the backlog"
            empty="The backlog is empty."
            fold
            action={
              backlog && (
                <Link to="/p/$projectId/views/$pluginId/$viewId" params={{ projectId, ...backlog }} className="ml-auto text-[12.5px] text-[#ff9a5f] hover:text-[#ffb98a]">
                  Backlog →
                </Link>
              )
            }
          >
            <ul aria-label="Up next" className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
              {placed.next.slice(0, 8).map(({ task }) => {
                const start = startButton(board, task);

                return (
                  <li key={task.id} className="flex items-center gap-3 px-3.5 py-2.5">
                    <span className="flex min-w-0 flex-1 flex-col">
                      <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: task.id }} className="truncate text-fg hover:underline">
                        <span className="font-mono text-subtle">#{task.number}</span> {task.title}
                      </Link>
                      <span className="flex min-w-0 items-center gap-1.5 truncate text-[11.5px] text-subtle">
                        <WorkflowTag board={board} task={task} />
                        <Badges board={board} task={task} />
                      </span>
                    </span>
                    {start && (
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => press(task, start)}
                        className="min-h-9 shrink-0 rounded-lg border border-line-strong px-3 text-[12.5px] text-fg hover:border-fg-2"
                      >
                        {start.label}
                      </button>
                    )}
                  </li>
                );
              })}
            </ul>
            {placed.next.length > 8 &&
              (backlog ? (
                <Link to="/p/$projectId/views/$pluginId/$viewId" params={{ projectId, ...backlog }} className="mt-2 text-[12.5px] text-[#ff9a5f] hover:text-[#ffb98a]">
                  And {placed.next.length - 8} more in the backlog
                </Link>
              ) : (
                <p className="mt-2 text-[12.5px] text-subtle">And {placed.next.length - 8} more in the backlog</p>
              ))}
          </Section>
        </div>

        <p aria-label="Done tasks" className="text-[13px] text-muted">
          <b className="text-fg">Done</b> · {today} today · {week} this week · {placed.done.length} in all
        </p>
      </div>
      {dialog}
      {focus && <FocusQueue projectId={projectId} board={board} queue={queue} working={placed.working.length} onClose={() => setFocus(false)} />}
    </div>
  );
}

/** Beside a task's title: whose it is (where several people sign in), sub-tasks split off, the review round asking for changes, its ticket and pull request with their status. */
export function Badges({ board, task }: { board: Board; task: Task }) {
  const people = usePeople(task.project_id);
  const subs = board.tasks.filter((t) => t.parent_id === task.id).length;
  const round = board.rounds.find((r) => r.task_id === task.id);
  const changes = round && round.verdict === "changes" && !round.handed_over;

  return (
    <>
      <AssigneeBadge people={people} task={task} />
      {changes && (
        <span className="rounded-full border border-[#5a4520] px-1.5 font-mono text-[10.5px] text-waiting" title={`The reviewer asked for changes ${round.number} ${round.number === 1 ? "time" : "times"}`}>
          Review {round.number}
          {round.limit ? `/${round.limit}` : ""}
        </span>
      )}
      {!!subs && (
        <span className="rounded-full border border-line px-1.5 font-mono text-[10.5px] text-muted" title="Tasks split off this one">
          {subs} {subs === 1 ? "sub-task" : "sub-tasks"}
        </span>
      )}
      <LinkBadges links={task.links} className="min-w-0 shrink" />
    </>
  );
}

/** On a card that waits for you: the branch changes nothing, so there is nothing to review. */
function NoChanges({ projectId, task, last }: { projectId: string; task: Task; last: { id: string; name: string } | undefined }) {
  const nothing = useNothingChanged(projectId, task.worktree_id);
  const move = useMoveTask();

  if (!nothing) return null;

  // Nothing to take on: finishing without it is a click here, not only on the task page.
  return (
    <>
      <ActionErrorDialog error={move.error} busy={move.isPending} onForce={() => move.variables && move.mutate({ ...move.variables, past_gates: true })} onClose={() => move.reset()} />
      <p className="flex flex-wrap items-center gap-x-2 text-[11.5px] text-subtle">
        No changes on the branch: nothing to commit.
        {last && last.id !== task.state && (
          <button type="button" disabled={move.isPending} onClick={() => move.mutate({ id: task.id, state: last.id })} className="text-accent hover:underline">
            Move to {last.name}
          </button>
        )}
      </p>
    </>
  );
}

/** A task that waits for a person (or is stuck): pills, how long, what is asked, and its buttons. */
function TurnCard({
  placed: { task, turn, why, place, session },
  board,
  projectId,
  press,
  busy,
}: {
  placed: Placed;
  board: Board;
  projectId: string;
  press: (task: Task, button: TaskButton) => void;
  busy: boolean;
}) {
  const at = whereOf(board, task);
  const stuck = place === "stuck";
  const move = useMoveTask();
  // A workflow without buttons (e.g. Docs) is moved by hand: on to its next column, from here too.
  const flow = taskWorkflow(board, task);
  const states = flow?.states ?? [];
  const next = turn?.kind === "button" && turn.buttons.length === 0 && flow?.free_moves ? states[states.findIndex((s) => s.id === task.state) + 1] : undefined;
  const asked = turn?.kind === "question" ? turn.text : next ? `Moved on by hand: ${next.name} is next.` : `Waits in ${at.column}.`;
  // A stuck agent is looked at in its session; a turn is taken on the task.
  const toAgent = !!session && !turn;

  return (
    <li className={clsx("relative flex flex-col gap-2 rounded-xl border p-3.5", stuck ? "border-[#7a3a34] bg-[#2a1614]" : "border-accent bg-[#2a1d12]")}>
      <div className="flex flex-wrap items-center gap-1.5 text-[11.5px]">
        <span className="font-mono text-subtle">#{task.number}</span>
        <WorkflowTag board={board} task={task} />
        <span className={clsx("rounded-full px-2 py-px", stuck ? "bg-[#ff8a801a] text-[#ff8a80]" : "bg-[#ffc53d1a] text-waiting")}>{at.column}</span>
        <Badges board={board} task={task} />
        {turn?.kind === "question" && <span className="rounded-full border border-[#5a4520] px-1.5 text-[10.5px] text-waiting">Asks you</span>}
        <span className="flex-1" />
        <span className="text-subtle">waits {timeAgo(task.state_entered_at)}</span>
      </div>
      <ActionErrorDialog error={move.error} busy={move.isPending} onForce={() => move.variables && move.mutate({ ...move.variables, past_gates: true })} onClose={() => move.reset()} />
      {/* How far along: the workflow's columns, this one in the colour of its turn. */}
      <Progress steps={at.steps} index={at.index} place={place} wide />
      <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: task.id }} className="line-clamp-2 font-medium leading-snug text-fg [overflow-wrap:anywhere] hover:underline">
        {task.title}
      </Link>
      {why && <p className="text-[13px] font-medium text-[#ff8a80]">{why}</p>}
      {/* Not the buttons again in words: they are right below. */}
      {turn && !(turn.kind === "button" && turn.buttons.length > 0) && <p className="line-clamp-2 text-[13px] text-fg-2">{asked}</p>}
      {/* Only where a button would commit, push or finish: a plan to review changes nothing yet. */}
      {turn?.kind === "button" && turn.buttons.some((b) => takesWorkOn(taskWorkflow(board, task), b.to)) && (
        <NoChanges projectId={projectId} task={task} last={flow?.free_moves ? states.at(-1) : undefined} />
      )}
      <LabelList labels={task.labels} />
      {stuck && !turn && session && (
        <p className="truncate font-mono text-[11.5px] text-muted">
          {harnessAndModel(session)} · {session.activity ?? session.state}
        </p>
      )}
      <div className="mt-auto flex flex-wrap justify-end gap-2 pt-1">
        {turn?.kind === "button" && turn.buttons.length > 0 ? (
          turn.buttons.map((b, i) => (
            <button
              key={b.id}
              type="button"
              disabled={busy}
              onClick={() => press(task, b)}
              className={clsx(
                "min-h-9 rounded-lg px-3 text-[13px] font-medium",
                i === turn.buttons.length - 1 ? "bg-accent text-[#1a0f06] hover:brightness-110" : "border border-line-strong text-fg hover:border-fg-2",
              )}
            >
              {b.label}
            </button>
          ))
        ) : next ? (
          <>
            <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: task.id }} className="flex min-h-9 items-center rounded-lg border border-line-strong px-3 text-[13px] font-medium text-fg hover:border-fg-2">
              Open
            </Link>
            <button
              type="button"
              disabled={move.isPending}
              onClick={() => move.mutate({ id: task.id, state: next.id })}
              className="min-h-9 rounded-lg bg-accent px-3 text-[13px] font-medium text-[#1a0f06] hover:brightness-110"
            >
              Move to {next.name}
            </button>
          </>
        ) : (
          <Link
            {...(toAgent && session ? { to: "/p/$projectId/sessions/$sessionId", params: { projectId, sessionId: session.id } } : { to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId: task.id } })}
            className="flex min-h-9 items-center rounded-lg bg-accent px-3 text-[13px] font-medium text-[#1a0f06] hover:brightness-110"
          >
            {turn?.kind === "question" ? "Answer" : toAgent ? "Look at the agent" : "Open"}
          </Link>
        )}
      </div>
    </li>
  );
}

/** One row per task: what its agent does now (or whose turn it is), workflow · column. */
function Rows({ label, items, board, projectId }: { label: string; items: Placed[]; board: Board; projectId: string }) {
  return (
    <ul aria-label={label} className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
      {items.map(({ task, session, why, place }) => {
        const at = whereOf(board, task);

        return (
          <li key={task.id} className="flex items-center gap-3 px-3.5 py-2.5">
            <span className={clsx("size-2 shrink-0 rounded-full", session ? "bg-[#7ed59b]" : "bg-waiting")} aria-hidden="true" />
            <span className="flex min-w-0 flex-1 flex-col">
              <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: task.id }} className="text-fg hover:underline sm:truncate max-sm:line-clamp-2">
                <span className="font-mono text-subtle">#{task.number}</span> {task.title}
              </Link>
              {/* On a phone it wraps: what it waits for is the point of the row, not to be cut. */}
              <span className="flex min-w-0 items-center gap-1.5 font-mono text-[11.5px] text-muted max-sm:flex-wrap">
                <WorkflowTag board={board} task={task} />
                <span className="truncate max-sm:whitespace-normal">{session ? `${harnessAndModel(session)} · ${session.activity ?? session.state}` : (why ?? at.column)}</span>
                <Badges board={board} task={task} />
              </span>
            </span>
            <span className="flex shrink-0 flex-col items-end gap-0.5 text-[11.5px] text-subtle">
              <span className="max-sm:hidden">{at.column}</span>
              <Progress steps={at.steps} index={at.index} place={place} />
            </span>
          </li>
        );
      })}
    </ul>
  );
}

function Section({
  title,
  count,
  note,
  tone,
  empty,
  fold,
  action,
  children,
}: {
  title: string;
  count: number;
  note?: string;
  tone?: string;
  empty: string;
  /** The section folds; open by default. */
  fold?: boolean;
  /** Beside the heading, on the right. */
  action?: React.ReactNode;
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(true);
  const Chevron = open ? ChevronDown : ChevronRight;

  return (
    // min-w-0: in the grid a long title would widen the section past a phone's screen.
    <section aria-label={title} className="flex min-w-0 flex-col gap-2.5">
      <h2 className="flex items-baseline gap-2">
        {fold ? (
          <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex items-baseline gap-2">
            <Chevron size={14} className="self-center text-subtle" aria-hidden="true" />
            <span className={clsx("text-[17px] font-semibold", tone ?? "text-fg")}>{title}</span>
          </button>
        ) : (
          <span className={clsx("text-[17px] font-semibold", tone ?? "text-fg")}>{title}</span>
        )}
        <span className="min-w-0 truncate text-[12.5px] text-subtle">
          {count}
          {note ? ` · ${note}` : ""}
        </span>
        {action}
      </h2>
      {open && (count === 0 ? <p className="text-[13px] text-subtle">{empty}</p> : children)}
    </section>
  );
}
