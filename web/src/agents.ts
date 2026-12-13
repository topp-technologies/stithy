import type { AgentSession, SessionState, Subrun } from "./api";

/**
 * How many of a session's sub-agents are still busy: harness-internal ones
 * that haven't ended, and spawned sessions that work, need the user, or have
 * busy sub-agents themselves.
 */
export function busySubagents(id: string, sessions: AgentSession[], subruns: Subrun[]): number {
  const internal = subruns.filter((r) => r.session_id === id && r.ended_at === null).length;

  const spawned = sessions.filter(
    (s) =>
      s.parent_id === id &&
      s.relation === "spawned" &&
      s.state !== "exited" &&
      (s.state !== "idle" || busySubagents(s.id, sessions, subruns) > 0),
  ).length;

  return internal + spawned;
}

/** An idle agent whose sub-agents still work is waiting for them, not done. */
export function shownState(state: SessionState, busy: number): SessionState {
  return state === "idle" && busy > 0 ? "working" : state;
}

export function waitingOnLabel(busy: number): string {
  return busy === 1 ? "waiting on a sub-agent" : `waiting on ${busy} sub-agents`;
}

/** Minutes a running turn has shown no sign of progress, once the daemon marked it quiet. */
export function quietMinutes(s: Pick<AgentSession, "state" | "quiet_since">, now = Date.now()): number | null {
  if (s.quiet_since === null || (s.state !== "working" && s.state !== "starting")) return null;

  return Math.max(1, Math.floor((now / 1000 - s.quiet_since) / 60));
}

export function quietLabel(s: Pick<AgentSession, "state" | "quiet_since">): string | null {
  const minutes = quietMinutes(s);

  return minutes === null ? null : `quiet for ${minutes} min`;
}

/** When an agent a usage limit stopped continues, as a time (with the day when not today). */
export function resumeTime(at: number, now = new Date()): string {
  const when = new Date(at * 1000);
  const time = when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

  return when.toDateString() === now.toDateString() ? time : `${when.toLocaleDateString([], { weekday: "short" })} ${time}`;
}

/** What a session's line says before its activity: quiet for a while, or waiting out a usage limit. */
export function statusNote(s: Pick<AgentSession, "state" | "quiet_since" | "resume_at">): string | null {
  if (s.state === "waiting" && s.resume_at !== null) return `usage limit · continues at ${resumeTime(s.resume_at)}`;

  return quietLabel(s);
}

/** The project's board assistant rather than a task's or a free session's agent. */
export function isAssistant(s: Pick<AgentSession, "role" | "task_id">): boolean {
  return s.role === "assistant" && !s.task_id;
}
