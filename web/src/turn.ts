import type { AgentSession, Board, Task, TaskButton, Workflow } from "./api";
import { ANY_STATE, buttons, inStage } from "./workflowEdit";
import { isDone, taskWorkflow, taskWorkflowOf } from "./workflows";

/** What a task waits for: a person's step of its workflow, an agent's question, or nothing. */
export type Turn = { kind: "button"; buttons: TaskButton[] } | { kind: "question"; session: AgentSession | null; text: string } | null;


/** An agent without a sign of progress this long is stuck (the daemon marks it quiet after 10). */
export const STUCK_QUIET_SECS = 15 * 60;

/** A task waiting for a person this long is stuck. */
export const STUCK_WAIT_SECS = 2 * 86_400;

/** Where a task stands on the board: the section of "Whose turn", and the group of the table. */
export type Place = "yours" | "stuck" | "working" | "theirs" | "next" | "done";

export interface Placed {
  task: Task;
  place: Place;
  /** What it waits for, when it waits for a person (also when stuck). */
  turn: Turn;
  /** The agent at work on it, or the one that went quiet or failed. */
  session?: AgentSession;
  /** Why it is stuck, or what it waits for when that isn't a person here. */
  why?: string;
}

/**
 * Whose turn it is on `task`: yours when an agent asks, or when no agent works on it between
 * the backlog and done: then the buttons of its workflow for people move it on, and without
 * any (a workflow moved by hand) it waits for you all the same.
 */
export function turnOf(board: Board, task: Task, sessions: AgentSession[]): Turn {
  const mine = sessions.filter((s) => s.task_id === task.id && s.state !== "exited");
  const asking = mine.find((s) => s.state === "waiting");

  if (asking) return { kind: "question", session: asking, text: asking.activity ?? "An agent asks." };

  if (task.question) return { kind: "question", session: null, text: task.question.questions.map((q) => q.question).join(" · ") };

  const flow = taskWorkflow(board, task);

  // Waiting in the backlog is "up next", and done is done: neither is a turn.
  if (task.state === flow.initial || isDone(board, task)) return null;

  if (mine.some((s) => s.state === "working" || s.state === "starting")) return null;

  const people = buttons(flow, task.state, task.stage).filter((b) => b.by !== "agents");

  // An open pull request with nothing to press waits for its reviewers, not for you.
  if (people.length === 0 && waitsForReviewers(flow, task.state, task.stage)) return null;

  return { kind: "button", buttons: people };
}

/** Whether the column (and stage) listens to its pull request: reviewers move it on. */
export function waitsForReviewers(flow: Workflow, state: string, stage: string | null): boolean {
  return flow.nodes.some((n) => n.type === "pull_request" && (n.state === state || n.state === ANY_STATE) && inStage(n, stage));
}

const days = (secs: number) => Math.max(1, Math.floor(secs / 86_400));

/**
 * The section a task belongs in. Stuck: an agent without a sign of progress for 15 minutes,
 * an agent that failed in the task's column, or a turn of a person waiting for two days.
 */
export function placeOf(board: Board, task: Task, sessions: AgentSession[], me: string | undefined, now = Date.now() / 1000): Placed {
  const flow = taskWorkflow(board, task);
  const turn = turnOf(board, task, sessions);
  const mine = sessions.filter((s) => s.task_id === task.id);
  const busy = mine.find((s) => s.state === "working" || s.state === "starting");

  if (busy?.quiet_since != null && now - busy.quiet_since >= STUCK_QUIET_SECS) {
    return { task, place: "stuck", turn, session: busy, why: `No sign of progress for ${Math.floor((now - busy.quiet_since) / 60)} min` };
  }

  if (busy) return { task, place: "working", turn, session: busy };
  const theirs = !!task.assignee_id && !!me && task.assignee_id !== me;

  if (turn) {
    // The agent of this column ended with an error, and nothing moved the task since.
    const failed = mine
      .filter((s) => s.relation !== "spawned" && s.state === "exited" && !!s.exit && s.exit.code !== 0 && s.updated_at >= task.state_entered_at)
      .at(-1);

    if (failed && turn.kind === "button") return { task, place: "stuck", turn, session: failed, why: `The agent failed (exit ${failed.exit!.code})` };

    if (!theirs && now - task.state_entered_at >= STUCK_WAIT_SECS) return { task, place: "stuck", turn, why: `Waits for ${days(now - task.state_entered_at)} days` };

    return { task, place: theirs ? "theirs" : "yours", turn };
  }

  if (isDone(board, task)) return { task, place: "done", turn };

  if (task.state === flow.initial) return { task, place: "next", turn };

  // Its pull request's reviewers have the turn: never stuck for that, however long they take.
  if (waitsForReviewers(flow, task.state, task.stage)) return { task, place: "theirs", turn, why: "Waits for the pull request's reviewers" };

  // Between the backlog and done, no agent and no turn: an agent waits (asks) or a helper runs.
  return { task, place: theirs ? "theirs" : "yours", turn };
}

/** The task's workflow and column (with the stage), as the pills and the table show them. */
export interface Where {
  workflow: string;
  /** The column's name, with the stage's: "Pull request · Check commits". */
  column: string;
  /** The column's place in its workflow, and how many it has. */
  index: number;
  count: number;
  /** The names of the workflow's columns, in order. */
  steps: string[];
}

export function whereOf(board: Board, task: Task): Where {
  const flow = taskWorkflow(board, task);
  const index = flow.states.findIndex((s) => s.id === task.state);
  const state = flow.states[index];
  const stage = state?.stages?.find((s) => s.id === task.stage);

  return {
    workflow: taskWorkflowOf(board, task)?.workflow.name ?? flow.name,
    column: stage ? `${state?.name} · ${stage.name}` : (state?.name ?? task.state),
    index,
    count: flow.states.length,
    steps: flow.states.map((s) => s.name),
  };
}

/** The first button for people in the task's column: how a backlog task starts. */
export function startButton(board: Board, task: Task): TaskButton | undefined {
  return buttons(taskWorkflow(board, task), task.state, task.stage).find((b) => b.by !== "agents");
}

/** The backlog's order (the position), across workflows; Up next and the backlog page read it. */
export const byOrder = (a: Task, b: Task) => a.position - b.position || a.number - b.number;
