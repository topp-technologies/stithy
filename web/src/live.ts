import { useEffect } from "react";
import { useQueryClient } from "@tanstack/react-query";

import type { AgentSession, Board, ServerEvent } from "./api";
import { agentsQuery, assistantQuery, sessionQuery, sessionsQuery, storeSession, storeTask } from "./queries";
import { text } from "./parse";

/** Folds a session update into the cross-project agents list. */
function storeAgent(qc: ReturnType<typeof useQueryClient>, session: AgentSession) {
  const agents = qc.getQueryData(agentsQuery.queryKey);

  if (!agents) return;
  const known = agents.some((a) => a.id === session.id);

  if (session.state === "exited") {
    if (known) qc.setQueryData(agentsQuery.queryKey, agents.filter((a) => a.id !== session.id));
  } else if (known) {
    qc.setQueryData(
      agentsQuery.queryKey,
      agents.map((a) =>
        a.id === session.id ? { ...a, ...session, recent: withStep(a.recent, session.activity) } : a,
      ),
    );
  } else {
    // New sessions need their project and task names from the server.
    void qc.invalidateQueries({ queryKey: agentsQuery.queryKey });
  }
}

/** The last steps with a new one added, like the server keeps them. */
function withStep(recent: string[], step: string | null): string[] {
  if (!step || recent.at(-1) === step) return recent;

  return [...recent, step].slice(-3);
}

const listeners = new Set<(event: ServerEvent) => void>();

/** Hears every server event the page gets (a plugin's frame passes some on); returns how to stop. */
export function onServerEvent(listener: (event: ServerEvent) => void): () => void {
  listeners.add(listener);

  return () => listeners.delete(listener);
}

/** Subscribes to server events and folds them into the query cache. */
const TUTORIAL_EVENTS = new Set<string>([
  "session",
  "task",
  "task_rounds",
  "worktrees_changed",
  "review_comments_changed",
  "workflow_changed",
  "library_changed",
]);

export function useLiveEvents() {
  const qc = useQueryClient();

  useEffect(() => {
    let socket: WebSocket | null = null;
    let retry = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let closed = false;

    const connect = () => {
      const proto = location.protocol === "https:" ? "wss:" : "ws:";
      socket = new WebSocket(`${proto}//${location.host}/api/events`);
      socket.onopen = () => {
        sendVisible();

        // Anything may have changed while we were disconnected.
        if (retry > 0) void qc.invalidateQueries();
        retry = 0;
      };

      socket.onmessage = (msg) => {
        const data = text(msg.data);

        if (data === undefined) return;
        // SAFETY: the server sends ServerEvents only; the type is generated from the server's.
        const event = JSON.parse(data) as ServerEvent;

        // The tutorial's checklist follows what happens in its example project.
        if (TUTORIAL_EVENTS.has(event.type)) void qc.invalidateQueries({ queryKey: ["tutorial"] });

        for (const listener of listeners) listener(event);

        switch (event.type) {
          case "session":
            storeSession(qc, event.session);

            if (event.session.role === "assistant" && !event.session.task_id) {
              qc.setQueryData(assistantQuery(event.session.project_id).queryKey, (old) =>
                old && (!old.session || old.session.id === event.session.id || old.session.created_at <= event.session.created_at)
                  ? { ...old, session: event.session }
                  : old,
              );
            }

            if (event.session.role === "assistant" && event.session.task_id) {
              // Its state, and whether queued messages went out.
              void qc.invalidateQueries({ queryKey: ["task-assistant", event.session.task_id] });
            }

            storeAgent(qc, event.session);
            void qc.invalidateQueries({ queryKey: ["chat", event.session.id] });
            break;
          case "session_usage":
            qc.setQueryData(sessionQuery(event.session_id).queryKey, (old) => (old ? { ...old, usage: event.usage } : old));
            break;
          case "usage_recorded":
            if (event.task_id) void qc.invalidateQueries({ queryKey: ["usage", event.task_id] });
            void qc.invalidateQueries({ queryKey: ["project-usage", event.project_id] });
            break;
          case "holds_changed":
            void qc.invalidateQueries({ queryKey: ["holds"] });
            void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] === "session" && q.queryKey.length === 2 });
            break;
          case "session_removed":
            qc.setQueryData(sessionsQuery(event.project_id).queryKey, (old) =>
              old ? { ...old, sessions: old.sessions.filter((s) => s.id !== event.session_id) } : old,
            );
            break;
          case "subrun":
            qc.setQueryData(sessionsQuery(event.project_id).queryKey, (old) => {
              if (!old) return old;
              const others = old.subruns.filter((r) => r.id !== event.subrun.id);

              return { ...old, subruns: [...others, event.subrun] };
            });
            void qc.invalidateQueries({ queryKey: ["chat", event.subrun.session_id] });
            void qc.invalidateQueries({ queryKey: agentsQuery.queryKey });
            break;
          case "worktrees_changed":
            void qc.invalidateQueries({ queryKey: ["worktrees", event.project_id] });
            break;
          case "worktree_changed":
            for (const key of ["changes", "diff", "files", "file"]) {
              void qc.invalidateQueries({ queryKey: [key, event.worktree_id] });
            }

            void qc.invalidateQueries({ queryKey: ["worktrees", event.project_id] });
            // New commits are part of the timeline.
            void qc.invalidateQueries({ queryKey: ["story"] });
            // And "since then" compares with the worktree as it is.
            void qc.invalidateQueries({ queryKey: ["since"] });
            void qc.invalidateQueries({ queryKey: ["since-diff"] });
            break;
          case "review_comments_changed":
            void qc.invalidateQueries({ queryKey: ["comments", event.worktree_id] });
            void qc.invalidateQueries({ queryKey: ["story"] });
            void qc.invalidateQueries({ queryKey: ["review-drafts", event.project_id] });
            // Comments that follow their code change rounds' statuses too.
            void qc.invalidateQueries({ queryKey: ["rounds"] });
            break;
          case "inbox_changed":
            void qc.invalidateQueries({ queryKey: ["inbox"] });
            break;
          case "runners_changed":
            void qc.invalidateQueries({ queryKey: ["runners"] });
            // Who is signed in says which runner their agents run on: none until one is paired.
            void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] === "session" });
            break;
          case "projects_changed":
            void qc.invalidateQueries({ queryKey: ["projects"] });
            void qc.invalidateQueries({ queryKey: ["members"] });
            void qc.invalidateQueries({ queryKey: ["people"] });
            break;
          case "task":
            storeTask(qc, event.task);
            // A sync may bring its tracker's comments, or hold back a change.
            void qc.invalidateQueries({ queryKey: ["story", event.task.id] });
            void qc.invalidateQueries({ queryKey: ["upstream", event.task.id] });

            if (qc.getQueryData(agentsQuery.queryKey)?.some((a) => a.task?.id === event.task.id)) {
              void qc.invalidateQueries({ queryKey: agentsQuery.queryKey });
            }

            break;
          case "task_removed":
            qc.setQueriesData<Board>({ queryKey: ["board", event.project_id] }, (old) =>
              old ? { ...old, tasks: old.tasks.filter((t) => t.id !== event.task_id) } : old,
            );
            break;
          case "task_activity":
            void qc.invalidateQueries({ queryKey: ["story", event.event.task_id] });
            break;
          case "task_document":
            void qc.invalidateQueries({ queryKey: ["task", event.task_id] });
            void qc.invalidateQueries({ queryKey: ["task-document", event.task_id, event.name] });
            void qc.invalidateQueries({ queryKey: ["story", event.task_id] });
            // Outputs announce themselves the same way.
            void qc.invalidateQueries({ queryKey: ["outputs", event.task_id] });
            break;
          case "workflow_changed":
            void qc.invalidateQueries({ queryKey: ["board", event.project_id] });
            void qc.invalidateQueries({ queryKey: ["task"] });
            break;
          case "assistant_changed":
            void qc.invalidateQueries({ queryKey: ["assistant", event.project_id] });
            break;
          case "imports_changed":
            void qc.invalidateQueries({ queryKey: ["imports", event.project_id] });
            break;
          case "task_pr_comments":
            void qc.invalidateQueries({ queryKey: ["pr-comments", event.task_id] });
            break;
          case "task_rounds":
            void qc.invalidateQueries({ queryKey: ["rounds", event.task_id] });
            void qc.invalidateQueries({ queryKey: ["story", event.task_id] });
            void qc.invalidateQueries({ queryKey: ["board", event.project_id] });
            break;
          case "library_changed":
            void qc.invalidateQueries({ queryKey: ["library"] });
            break;
          case "resync":
            void qc.invalidateQueries();
            break;
        }
      };

      socket.onclose = () => {
        if (closed) return;
        retry += 1;
        timer = setTimeout(connect, Math.min(1000 * 2 ** retry, 15_000));
      };
    };

    // Whether this page is in front of you: emails wait while it is.
    const sendVisible = () => {
      if (socket?.readyState === WebSocket.OPEN) {
        socket.send(JSON.stringify({ type: "visible", value: document.visibilityState === "visible" }));
      }
    };

    document.addEventListener("visibilitychange", sendVisible);
    connect();

    return () => {
      closed = true;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", sendVisible);
      socket?.close();
    };
  }, [qc]);
}
