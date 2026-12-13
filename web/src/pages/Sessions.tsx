import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi } from "@tanstack/react-router";
import clsx from "clsx";
import { Bot, Plus } from "lucide-react";

import { busySubagents, statusNote, shownState, waitingOnLabel } from "../agents";
import { sessionQuery } from "../auth";
import type { AgentSession, SessionState, Subrun } from "../api";
import { NewSessionDialog } from "../components/NewSessionDialog";
import { StateDot, stateLabel } from "../components/StateDot";
import { Button, ErrorText, PageHeader, timeAgo } from "../components/ui";
import { harnessAndModel, useStarter } from "../models";
import { StartedBy } from "../components/StartedBy";
import { capitalize } from "../sessionName";
import { agentsQuery, boardQuery, sessionsQuery } from "../queries";

const route = getRouteApi("/app/p/$projectId");

type Group = "waiting" | "theirs" | "working" | "idle" | "exited";

const groups: { id: Group; title: string; className: string }[] = [
  { id: "waiting", title: "NEEDS YOU", className: "text-[#ffb98a]" },
  // Waiting on a task assigned to someone else, who is told.
  { id: "theirs", title: "WAITS FOR OTHERS", className: "text-muted" },
  { id: "working", title: "WORKING", className: "text-working" },
  { id: "idle", title: "IDLE", className: "text-muted" },
  { id: "exited", title: "EXITED", className: "text-subtle" },
];

const groupOf = (state: SessionState): Group =>
  state === "waiting" ? "waiting" : state === "idle" ? "idle" : state === "exited" ? "exited" : "working";

/** A session as listed, with what the row shows besides the session itself. */
interface Entry {
  session: AgentSession;
  projectId: string;
  /** The task's own title: a session named after it is called by its role. */
  taskTitle?: string;
  /** The task's number: a row with a task leads with it, not with the session's. */
  taskNumber?: number;
  project?: string;
  /** Who its task is assigned to. */
  assignee?: string | null;
}

/**
 * The agents of the project (or of all projects), by what they need: the
 * user, nothing yet, new work. Forks and spawned sessions sit under their
 * parent, sub-agents under the session they run in.
 */
export function SessionsPage() {
  const { projectId } = route.useParams();
  const [scope, setScope] = useState<"project" | "all">("project");
  const sessions = useQuery(sessionsQuery(projectId));
  const board = useQuery(boardQuery(projectId));
  const agents = useQuery({ ...agentsQuery, enabled: scope === "all" });
  const [creating, setCreating] = useState(false);
  const [showExited, setShowExited] = useState(false);
  const me = useQuery(sessionQuery).data?.user.id;

  const all = scope === "all";

  const list: Entry[] = useMemo(() => {
    if (all) {
      return (agents.data ?? []).map((a) => ({
        session: a,
        projectId: a.project_id,
        project: a.project_name,
        taskTitle: a.task?.title,
        taskNumber: a.task?.number,
        assignee: a.task?.assignee_id,
      }));
    }

    const tasks = new Map((board.data?.tasks ?? []).map((t) => [t.id, t]));

    return (sessions.data?.sessions ?? []).map((s) => {
      const t = s.task_id ? tasks.get(s.task_id) : undefined;

      return { session: s, projectId, taskTitle: t?.title, taskNumber: t?.number, assignee: t?.assignee_id };
    });
  }, [all, agents.data, sessions.data, board.data, projectId]);

  const subruns = useMemo(
    () => (all ? (agents.data ?? []).flatMap((a) => a.subagents) : (sessions.data?.subruns ?? [])),
    [all, agents.data, sessions.data],
  );

  const tree = useMemo(() => buildTree(list, subruns), [list, subruns]);
  const plain = list.map((e) => e.session);
  const state = (s: AgentSession) => shownState(s.state, busySubagents(s.id, plain, subruns));
  const byGroup = new Map<Group, Entry[]>();

  for (const e of tree.roots) {
    const shown = groupOf(state(e.session));
    const g = shown === "waiting" && e.assignee && e.assignee !== me ? "theirs" : shown;
    byGroup.set(g, [...(byGroup.get(g) ?? []), e]);
  }

  const exitedCount = byGroup.get("exited")?.length ?? 0;
  const error = all ? agents.error : sessions.error;
  const loaded = all ? agents.isSuccess : sessions.isSuccess;

  return (
    <div className="@container/agents flex min-h-full flex-col">
      <PageHeader title="Agents" appTitle>
        <div role="group" aria-label="Show agents of" className="flex gap-1.5">
          {(["project", "all"] as const).map((s) => (
            <button
              key={s}
              type="button"
              aria-pressed={scope === s}
              onClick={() => setScope(s)}
              className={clsx(
                "min-h-8 rounded-full px-3 text-[13px] max-sm:min-h-10",
                scope === s ? "bg-accent-soft font-semibold text-[#ffb98a]" : "border border-line text-muted hover:text-fg",
              )}
            >
              {s === "project" ? "This project" : "All projects"}
            </button>
          ))}
        </div>
        {!all && (
          <label className="flex items-center gap-2 text-muted">
            <input type="checkbox" checked={showExited} onChange={(e) => setShowExited(e.target.checked)} className="accent-accent" />
            Show exited
          </label>
        )}
        <Button variant="primary" onClick={() => setCreating(true)}>
          <Plus size={15} aria-hidden="true" /> New session
        </Button>
      </PageHeader>
      <div className="flex w-full flex-col gap-6 p-3 sm:p-6">
        <ErrorText error={error} />
        {loaded && tree.roots.filter((e) => showExited || groupOf(state(e.session)) !== "exited").length === 0 && (
          <div className="mx-auto mt-8 max-w-md rounded-xl border border-line bg-surface p-8 text-center">
            <p className="font-medium">{all || exitedCount > 0 ? "No agents are running" : "No agents yet"}</p>
            <p className="mt-1 text-subtle">
              Start Claude Code or pi in one of the project's worktrees.
              {!all && exitedCount > 0 && (
                <>
                  {" "}
                  <button type="button" onClick={() => setShowExited(true)} className="text-accent hover:underline">
                    {exitedCount === 1 ? "Show the exited one" : `Show the ${exitedCount} exited`}
                  </button>
                </>
              )}
            </p>
            <Button variant="primary" className="mt-4" onClick={() => setCreating(true)}>
              New session
            </Button>
          </div>
        )}
        {groups.map((g) => {
            const entries = byGroup.get(g.id) ?? [];

            if (!entries.length || (g.id === "exited" && !showExited)) return null;

            return (
              <section key={g.id} aria-label={g.title.toLowerCase()} className="flex flex-col gap-1.5">
                <h2 className={clsx("px-1 font-mono text-[11px] font-medium tracking-[0.1em]", g.className)}>
                  {g.title} · {entries.reduce((n, e) => n + shownCount(e, tree, showExited), 0)}
                </h2>
                <ul className="flex flex-col overflow-hidden rounded-xl border border-line">
                  {entries.map((e) => (
                    <SessionNode key={e.session.id} entry={e} tree={tree} depth={0} state={state} showExited={showExited} />
                  ))}
                </ul>
              </section>
            );
          })}
      </div>
      <NewSessionDialog projectId={projectId} open={creating} onClose={() => setCreating(false)} />
    </div>
  );
}

interface Tree {
  roots: Entry[];
  children: Map<string, Entry[]>;
  subruns: Map<string, Subrun[]>;
}

function buildTree(entries: Entry[], subruns: Subrun[]): Tree {
  const ids = new Set(entries.map((e) => e.session.id));
  const children = new Map<string, Entry[]>();
  const roots: Entry[] = [];

  for (const e of [...entries].sort((a, b) => b.session.updated_at - a.session.updated_at)) {
    const parent = e.session.parent_id;

    if (parent && ids.has(parent)) children.set(parent, [...(children.get(parent) ?? []), e]);
    else roots.push(e);
  }

  const runs = new Map<string, Subrun[]>();

  for (const r of subruns) runs.set(r.session_id, [...(runs.get(r.session_id) ?? []), r]);

  return { roots, children, subruns: runs };
}

/** A session and the ones started from it that the list shows. */
function shownCount(entry: Entry, tree: Tree, showExited: boolean): number {
  const kids = (tree.children.get(entry.session.id) ?? []).filter((k) => showExited || k.session.state !== "exited");

  return 1 + kids.reduce((n, k) => n + shownCount(k, tree, showExited), 0);
}

function SessionNode({
  entry,
  tree,
  depth,
  state,
  showExited,
}: {
  entry: Entry;
  tree: Tree;
  depth: number;
  state: (s: AgentSession) => SessionState;
  showExited: boolean;
}) {
  const s = entry.session;
  const starter = useStarter();
  const shown = state(s);
  const kids = (tree.children.get(s.id) ?? []).filter((k) => showExited || k.session.state !== "exited");
  const runs = tree.subruns.get(s.id) ?? [];
  const activeRuns = runs.filter((r) => r.ended_at === null);
  const shownRuns = s.state === "exited" ? [] : activeRuns;
  const busy = activeRuns.length + kids.filter((k) => k.session.state === "working").length;

  const activity =
    shown !== s.state
      ? waitingOnLabel(busy)
      : s.state === "exited"
        ? `exited · ${timeAgo(s.updated_at)}`
        : (statusNote(s) ?? s.activity ?? stateLabel[s.state]);

  const indent = 16 + depth * 26;

  return (
    <>
      <li className="border-b border-line last:border-b-0">
        <Link
          to="/p/$projectId/sessions/$sessionId"
          params={{ projectId: entry.projectId, sessionId: s.id }}
          style={{ paddingLeft: indent }}
          className={clsx(
            "grid min-h-12 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-0.5 py-2.5 pr-4 hover:bg-surface-2 @3xl/agents:grid-cols-[minmax(0,1fr)_minmax(0,16rem)_12rem_9rem]",
            shown === "waiting" && "bg-[#221a12]",
          )}
        >
          <span className="flex min-w-0 items-center gap-2.5">
            <StateDot state={shown} />
            {/* One number per row: a task's agent is listed under its task, the agent itself on the line below. */}
            <span className="font-mono text-[12px] text-subtle">#{entry.taskNumber ?? s.number}</span>
            <span className="truncate font-medium text-fg">{entry.taskNumber !== undefined ? entry.taskTitle : s.title}</span>
            <StartedBy session={s} className="!size-5 !text-[8.5px]" />
            {s.relation !== "root" && (
              <span className="shrink-0 rounded-full bg-surface-2 px-2 font-mono text-[10px] text-muted">{s.relation}</span>
            )}
          </span>
          <span className="truncate font-mono text-[12px] text-muted @max-3xl/agents:col-start-1 @max-3xl/agents:row-start-2 @max-3xl/agents:pl-[18px]">
            {entry.project ? `${entry.project} · ` : ""}
            {entry.taskNumber !== undefined ? agentLine(s, entry.taskTitle) : starter(s.started_by) ? `started by ${starter(s.started_by)}` : "no task"}
          </span>
          <span className="truncate font-mono text-[12px] text-fg-2 @max-3xl/agents:hidden">{harnessAndModel(s)}</span>
          <span
            className={clsx(
              "truncate text-right font-mono text-[12px] @max-3xl/agents:col-start-2 @max-3xl/agents:row-start-1",
              shown === "waiting" ? "text-[#ffb98a]" : shown === "working" ? "text-working" : "text-subtle",
            )}
          >
            {activity}
          </span>
        </Link>
      </li>
      {shownRuns.map((r) => (
        <li
          key={r.id}
          style={{ paddingLeft: indent + 26 }}
          className="flex min-h-9 items-center gap-2 border-b border-line py-1.5 pr-4 text-[12px] text-muted last:border-b-0"
        >
          <Bot size={13} className="shrink-0 text-accent" aria-hidden="true" />
          <span className="shrink-0">sub-agent{r.agent_type ? ` · ${r.agent_type}` : ""}</span>
          {r.description && <span className="truncate text-subtle">{r.description}</span>}
          <StateDot state="working" className="ml-auto" />
        </li>
      ))}
      {kids.map((k) => (
        <SessionNode key={k.session.id} entry={k} tree={tree} depth={depth + 1} state={state} showExited={showExited} />
      ))}
    </>
  );
}

/** Under its task's title, which agent of the task a row is: its role, or "agent #3", and its own title where it has one. */
function agentLine(s: AgentSession, taskTitle: string | undefined): string {
  const who = s.role ? capitalize(s.role) : `agent #${s.number}`;

  return s.title && s.title !== taskTitle ? `${who} · ${s.title}` : who;
}
