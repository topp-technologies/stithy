import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Bot, Check, Columns2, Copy, FileDiff, GitFork, Info, MessageSquare, Play, Send, Square, SquareTerminal, Trash2, Undo2, X } from "lucide-react";
import { formatCost, isEmpty, usageDetail, usageLabel } from "../usage";

import { busySubagents, quietMinutes, resumeTime } from "../agents";
import type { Machine } from "@/gen/Machine";
import type { AgentSession, AgentUsage, SessionDetail, SessionExit, Subrun, WorktreeView } from "../api";
import { PreviewToggle, PromptField } from "../components/PromptField";
import { ModePicker } from "../components/ModePicker";
import { assistantMessage } from "../components/AssistantChat";
import { UsageMeters } from "../components/UsageMeters";
import { AttachButton, AttachmentList, useAttachments } from "../components/Attachments";
import { AgentWorking } from "../components/AgentWorking";
import { BackButton } from "../components/BackButton";
import { AgentQuestion, ChatQuestion } from "../components/AgentQuestion";
import { ChangesView } from "../components/ChangesView";
import { ChatView } from "../components/ChatView";
import { Dialog } from "../components/Dialog";
import { SandboxBadge, sandboxNote, sandboxReason } from "../components/SandboxBadge";
import { StateDot, StatePill, stateLabel } from "../components/StateDot";
import { MoreMenu } from "../components/MoreMenu";
import { PermissionButtons, PermissionChoices, asksPermission, asksQuestions, hasNoTerminal } from "../components/PermissionButtons";
import { KeyBar, TerminalView } from "../components/TerminalView";
import { Button, ErrorText, Field, Select, Textarea, ago } from "../components/ui";
import {
  boardQuery,
  sessionQuery,
  sessionsQuery,
  useDeleteSession,
  useForkSession,
  useResumeSession,
  useCancelResume,
  useInterruptSession,
  useSendPrompt,
  useStopSession,
  worktreesQuery,
  profilesQuery,
} from "../queries";
import { folderName, worktreeLabel } from "../worktree";
import { modelName, useStarter } from "../models";
import { sessionQuery as meQuery } from "../auth";
import { displayName, usersQuery } from "../users";
import { StartedBy } from "../components/StartedBy";
import { harnessName } from "../harness";
import { ConfirmDelete } from "../components/ConfirmDelete";
import { copyText } from "../clipboard";
import { capitalize, sessionName } from "../sessionName";

const route = getRouteApi("/app/p/$projectId/sessions/$sessionId");
const pluginRoute = getRouteApi("/app/marketplace/develop/$collection/$plugin/sessions/$sessionId");

/** Where a session's page sits: in its project, or under the plugin it develops. */
type Place = { kind: "project" } | { kind: "plugin"; collection: string; plugin: string };

export function SessionPage() {
  const { projectId, sessionId } = route.useParams();
  const { agent, view } = route.useSearch();

  return <SessionView projectId={projectId} sessionId={sessionId} agent={agent} wanted={view} place={{ kind: "project" }} />;
}

/** A plugin's development session, under its development page. */
export function PluginSessionPage({ projectId }: { projectId: string }) {
  const { collection, plugin, sessionId } = pluginRoute.useParams();

  return <SessionView projectId={projectId} sessionId={sessionId} place={{ kind: "plugin", collection, plugin }} />;
}

/** A link to another session in the same place. */
function SessionLink({ place, projectId, sessionId, className, children }: { place: Place; projectId: string; sessionId: string; className?: string; children: React.ReactNode }) {
  if (place.kind === "plugin") {
    return (
      <Link to="/marketplace/develop/$collection/$plugin/sessions/$sessionId" params={{ collection: place.collection, plugin: place.plugin, sessionId }} className={className}>
        {children}
      </Link>
    );
  }

  return (
    <Link to="/p/$projectId/sessions/$sessionId" params={{ projectId, sessionId }} className={className}>
      {children}
    </Link>
  );
}

function SessionView({ projectId, sessionId, agent, wanted, place }: { projectId: string; sessionId: string; agent?: string; wanted?: "terminal"; place: Place }) {
  const detail = useQuery(sessionQuery(sessionId));
  const list = useQuery(sessionsQuery(projectId));
  const worktrees = useQuery(worktreesQuery(projectId));
  const stop = useStopSession();
  const interrupt = useInterruptSession();
  const resume = useResumeSession();
  const remove = useDeleteSession(projectId);
  const navigate = useNavigate();
  const [forking, setForking] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [infoOpen, setInfoOpen] = useState(false);
  // Right after Stop (one tap on a phone), Resume is its undo for a while, and says so.
  const [undoable, setUndoable] = useState(false);
  useEffect(() => {
    if (!stop.isSuccess) return;
    setUndoable(true);
    const timer = setTimeout(() => setUndoable(false), 15_000);

    return () => clearTimeout(timer);
  }, [stop.isSuccess, stop.submittedAt]);
  const me = useQuery(meQuery).data?.user.id;
  const users = useQuery(usersQuery);
  const [unlocked, unlock] = useUnlocked(sessionId);
  // Chat and terminal side by side where there is room, else one at a time.
  const [view, setView] = useState<"split" | "chat" | "terminal" | "changes">("split");
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  const roomy = useWidth(root) >= 1100;
  // "Answer" in the agent list opens the terminal.
  useEffect(() => {
    if (wanted) setView(wanted);
  }, [wanted, sessionId]);
  const [subagent, setSubagent] = useState<string | null>(agent ?? null);
  useEffect(() => setSubagent(agent ?? null), [agent, sessionId]);

  const sendRef = useRef<((data: string) => void) | null>(null);
  const [ctrlArmed, setCtrlArmed] = useState(false);
  const ctrlRef = useRef({ armed: false, onUsed: () => {} });
  ctrlRef.current = { armed: ctrlArmed, onUsed: () => setCtrlArmed(false) };
  const sendKey = useCallback((seq: string) => sendRef.current?.(seq), []);

  // The list cache gets live updates; prefer it over the possibly older detail.
  const live = list.data?.sessions.find((s) => s.id === sessionId);
  const session: SessionDetail | undefined = detail.data ? { ...detail.data, ...live } : undefined;
  const worktree = worktrees.data?.find((w) => w.id === session?.worktree_id);
  const board = useQuery({ ...boardQuery(projectId), enabled: place.kind === "project" });
  const task = board.data?.tasks.find((t) => t.id === session?.task_id);

  // Up a level: its task, or the list of sessions.
  const taskId = session?.task_id;

  const up = useCallback(() => {
    if (place.kind === "plugin") void navigate({ to: "/marketplace/develop/$collection/$plugin", params: { collection: place.collection, plugin: place.plugin } });
    else if (taskId) void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId } });
    else void navigate({ to: "/p/$projectId/sessions", params: { projectId } });
  }, [navigate, projectId, taskId, place]);

  if (detail.error) {
    return (
      <div className="p-6">
        <ErrorText error={detail.error} />
      </div>
    );
  }

  if (!session) return <div className="p-6 text-subtle">Loading…</div>;

  const running = session.state !== "exited";
  // Someone else's agent: what you type goes to it as theirs, so the prompt opens after saying so, once.
  const owner = session.user_id && me && session.user_id !== me ? users.data?.find((u) => u.id === session.user_id) : undefined;
  const theirs = !!session.user_id && !!me && session.user_id !== me;
  const mayType = session.can_type;
  const canType = mayType && (!theirs || unlocked);
  const ownerName = owner ? displayName(owner) : "Its person";
  // An agent Stithy talks to over the Agent Client Protocol has no terminal: the chat is the session.
  const noTerminal = hasNoTerminal(session);

  const notYours = session.plugin_id
    ? "A development session works in its person's own copy of the plugin; only they can type into it. Start your own on the plugin's page"
    : `${ownerName}'s agent, on ${session.machine?.name ?? "a removed runner"}: say you type into it as theirs first`;

  const showSplit = view === "split" && roomy && running && canType && !noTerminal;
  const showTerminal = view === "terminal" && running && canType && !noTerminal;
  const showChanges = view === "changes" && !!session.worktree_id;
  // The transcript only changes while the agent works.
  const polling = running && session.state !== "idle";
  const error = stop.error ?? interrupt.error ?? resume.error;
  const subruns = list.data?.subruns ?? [];
  const openRun = subruns.find((r) => r.session_id === session.id && r.agent_id === subagent);

  const terminal = (
    <div className="flex min-h-0 flex-1 flex-col gap-2.5 p-2.5 sm:p-3.5">
      <div className="min-h-[120px] flex-1">
        <TerminalView key={session.terminal} sessionId={session.id} sendRef={sendRef} ctrlRef={ctrlRef} />
      </div>
      <div className="sm:hidden">
        <KeyBar send={sendKey} ctrlArmed={ctrlArmed} onToggleCtrl={() => setCtrlArmed((v) => !v)} />
      </div>
      <div className="max-sm:hidden">
        <SshHint command={session.attach_command} />
      </div>
    </div>
  );

  const chat = (
    <>
      <ChatView
        sessionId={session.id}
        live={polling}
        // An assistant's prompts carry Stithy's line on the task first: show the user's own words, as its chat does.
        userMessage={session.role === "assistant" ? assistantMessage : undefined}
        onOpenSubagent={setSubagent}
        className="flex-1"
        empty={running && canType ? "No messages yet. Send a prompt below to start the conversation." : running ? "No messages yet." : "This session has no recorded conversation."}
      />
      <div className="flex flex-col gap-2 border-t border-line p-2.5 sm:p-3.5">
        {/* Offline, nobody here knows whether it still thinks: the notice says why. */}
        {session.machine?.online !== false && <AgentWorking session={session} />}
        {quietMinutes(session) !== null && <QuietBanner session={session} onTerminal={noTerminal ? undefined : () => setView("terminal")} />}
        {session.state === "waiting" && canType && (
          <div className="flex flex-wrap items-center gap-2 rounded-lg bg-waiting-soft px-3 py-2 text-[#f5d59a]">
            <span className="min-w-48 flex-1 [overflow-wrap:anywhere]">
              {session.resume_at !== null ? (
                <>
                  <span className="font-medium text-waiting">{session.activity ?? "Usage limit reached"}.</span> It continues on its own
                  at {resumeTime(session.resume_at)}.
                </>
              ) : (
                <>
                  <span className="font-medium text-waiting">Needs you:</span> {session.activity ?? "the agent is waiting"}
                </>
              )}
            </span>
            {asksPermission(session) && (noTerminal ? <PermissionChoices session={session} /> : <PermissionButtons session={session} />)}
            {session.resume_at !== null && <CancelResumeButton session={session} />}
            {endedBadly(session) ? (
              <ContinueButton session={session} label={session.resume_at !== null ? "Continue now" : "Continue"} />
            ) : noTerminal ? null : (
              <Button onClick={() => setView("terminal")}>
                <SquareTerminal size={14} aria-hidden="true" /> Answer in the terminal
              </Button>
            )}
          </div>
        )}
        {running && session.machine && !session.machine.online && (
          <p role="status" className="rounded-lg border border-line bg-waiting-soft/40 px-3 py-2 text-[13px] text-fg-2">
            <span className="font-medium text-waiting">{session.machine.name} is offline.</span> The agent keeps working there; this page picks up when its runner is back.
          </p>
        )}
        {running && !mayType ? (
          <p className="text-center text-[12px] text-subtle">{notYours}.</p>
        ) : running && !canType ? (
          <TheirAgent name={ownerName} machine={session.machine?.name} onUnlock={unlock} />
        ) : running ? (
          <PromptComposer session={session} usage={detail.data?.usage} />
        ) : (
          <>
            {session.held && (
              <p role="status" className="rounded-lg border border-line bg-waiting-soft/40 px-3 py-2 text-[13px] text-fg-2">
                <span className="font-medium text-waiting">Paused.</span> {session.held} It goes on by itself once nothing holds it.
              </p>
            )}
            {session.exit && !session.held && <ExitNotice exit={session.exit} />}
            <p className="text-center text-[12px] text-subtle">
              This session has exited. Resume continues the conversation; Fork starts a new branch of it.
              {session.spent && !isEmpty(session.spent) && (
                <span title={usageDetail(session.spent)} className="block tabular-nums">
                  {formatCost(session.spent) ? "Cost" : "Used"}: {usageLabel(session.spent)}
                </span>
              )}
            </p>
          </>
        )}
      </div>
    </>
  );

  return (
    <div ref={setRoot} className="@container/session flex h-full min-h-0 flex-col">
      {/* Where the toolbar would squeeze the title (a phone, the side panel), it goes to a row of its own. */}
      <header className="flex min-h-13 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-2 sm:px-5">
        <BackButton up={up} />
        {/* The title keeps its room; the details beside it give way first. */}
        <div className="flex min-w-0 shrink grow basis-52 items-center gap-2.5 @2xl/session:grow-0 @2xl/session:basis-auto">
          <span className="shrink-0 font-mono text-[12px] text-subtle max-sm:hidden">#{session.number}</span>
          {/* Named by its role where the workflow named it after the task; the task is the line under it. */}
          <div className="min-w-12">
            <h1 className="truncate font-semibold" title={session.title}>
              {sessionName(session, task?.title)}
            </h1>
            {task && sessionName(session, task.title) !== session.title && (
              <p className="truncate text-[11.5px] text-subtle @2xl/session:hidden">
                #{task.number} {task.title}
              </p>
            )}
          </div>
          <span className="flex shrink-0 items-center gap-2.5">
            <StatePill compact state={session.state} busy={busySubagents(session.id, list.data?.sessions ?? [], list.data?.subruns ?? [])} />
            <SandboxBadge session={session} />
          </span>
        </div>
        {/* Only where there is room for them: in a side panel they would be cut off behind the toolbar. */}
        <div className="hidden min-w-0 shrink-[100] items-center gap-2.5 overflow-hidden @2xl/session:flex">
          {task && (
            <Link
              to="/p/$projectId/tasks/$taskId"
              params={{ projectId, taskId: task.id }}
              className="shrink-0 rounded bg-accent-soft px-2 py-0.5 text-[12px] text-[#ffb98a]"
            >
              Task #{task.number}
            </Link>
          )}
          <span className="hidden truncate text-[12px] text-subtle md:inline">
            {session.harness}
            {worktree ? <> · <span className="font-mono">{worktreeLabel(worktree)}</span></> : null}
            {session.activity && running ? ` · ${session.activity}` : ""}
          </span>
        </div>
        <div role="toolbar" aria-label="Session actions" className="ml-auto flex shrink-0 items-center gap-1.5">
          <div role="group" aria-label="View" className="flex rounded-lg border border-line-strong p-0.5">
            {roomy && !noTerminal && (
              <ViewButton
                active={showSplit}
                onClick={() => setView("split")}
                label="Split"
                disabled={!running || !canType}
                title="Chat and the live terminal side by side"
              >
                <Columns2 size={14} aria-hidden="true" />
              </ViewButton>
            )}
            <ViewButton active={!showSplit && !showTerminal && !showChanges} onClick={() => setView("chat")} label="Chat">
              <MessageSquare size={14} aria-hidden="true" />
            </ViewButton>
            {!noTerminal && (
              <ViewButton
                active={showTerminal}
                onClick={() => setView("terminal")}
                label="Terminal"
                disabled={!running || !canType}
                title={!canType ? notYours : running ? "The agent's live terminal" : "The terminal is gone once the session exits"}
              >
                <SquareTerminal size={14} aria-hidden="true" />
              </ViewButton>
            )}
            {session.worktree_id && (
              <ViewButton
                active={showChanges}
                onClick={() => setView("changes")}
                label="Changes"
                title="What the agent changed, for review"
              >
                <FileDiff size={14} aria-hidden="true" />
              </ViewButton>
            )}
          </div>
          {/* An agent without a terminal at work is interrupted instead, and stays: then Stop waits in "…". */}
          {running && noTerminal && session.state !== "idle" && session.state !== "starting" ? (
            <Button onClick={() => interrupt.mutate(session.id)} disabled={interrupt.isPending || !canType} title="Stop what the agent is doing; it stays, ready for your next prompt">
              <Square size={14} aria-hidden="true" /> Interrupt
            </Button>
          ) : running && noTerminal && session.state !== "idle" ? null : running ? (
            <Button onClick={() => stop.mutate(session.id)} disabled={stop.isPending} title="End the agent's process; Resume brings it back later">
              <Square size={14} aria-hidden="true" /> {stop.isPending ? "Stopping…" : "Stop"}
            </Button>
          ) : (
            <>
            {stop.isSuccess && (
              <span role="status" className="text-[12.5px] text-subtle">
                Stopped
              </span>
            )}
            <Button
              variant="primary"
              onClick={() => resume.mutate(session.id, { onSuccess: () => setUndoable(false) })}
              disabled={resume.isPending || !session.harness_session_id || !canType}
              title={canType ? (undoable ? "Start the agent again where it was" : undefined) : notYours}
            >
              {undoable ? <Undo2 size={14} aria-hidden="true" /> : <Play size={14} aria-hidden="true" />} {undoable ? "Undo" : "Resume"}
            </Button>
            </>
          )}
          <MoreMenu
            label="More session actions"
            items={[
              ...(running && noTerminal && session.state !== "idle"
                ? [
                    {
                      label: "Stop",
                      icon: <Square size={15} aria-hidden="true" />,
                      onSelect: () => stop.mutate(session.id),
                      disabled: stop.isPending,
                      title: "End the agent's process; it can be resumed later",
                    },
                  ]
                : []),
              {
                label: "Fork",
                icon: <GitFork size={15} aria-hidden="true" />,
                onSelect: () => setForking(true),
                disabled: !session.harness_session_id || !canType,
                title: canType ? "Fork the conversation into a new session" : notYours,
              },
              {
                label: "Details",
                icon: <Info size={15} aria-hidden="true" />,
                onSelect: () => setInfoOpen(true),
                className: "lg:hidden",
              },
              {
                label: "Delete session",
                icon: <Trash2 size={15} aria-hidden="true" />,
                danger: true,
                onSelect: () => {
                  remove.reset();
                  setDeleting(true);
                },
              },
            ]}
          />
        </div>
      </header>
      <ConfirmDelete
        open={deleting}
        title={`Delete session #${session.number}?`}
        goes={running ? ["The agent is running: it is stopped first."] : []}
        stays="The harness keeps its own transcript; files the agent changed stay in the worktree."
        confirm="Delete session"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate(session.id, { onSuccess: up })}
        onClose={() => setDeleting(false)}
      />
      {/* This agent's question waits on the task: answerable here too. */}
      {task?.question?.session_id === session.id && <AgentQuestion projectId={projectId} task={task} />}
      {/* A chat's agent asks with its own question tool and waits on the answers. */}
      {asksQuestions(session) && <ChatQuestion session={session} />}
      {error && (
        <div className="px-3 pt-3 sm:px-5">
          <ErrorText error={error} />
        </div>
      )}

      <div className="flex min-h-0 flex-1">
        <section className="flex min-w-0 flex-1 flex-col">
          {showChanges && session.worktree_id ? (
            <ChangesView projectId={projectId} worktreeId={session.worktree_id} sessionId={session.id} className="flex-1" />
          ) : showSplit ? (
            <div className="grid min-h-0 flex-1 grid-cols-2">
              <div className="flex min-h-0 min-w-0 flex-col border-r border-line">{chat}</div>
              <div className="flex min-h-0 min-w-0 flex-col bg-[#0d0c0a]">{terminal}</div>
            </div>
          ) : showTerminal ? (
            terminal
          ) : (
            chat
          )}
        </section>
        <aside
          className={clsx(
            "hidden shrink-0 flex-col border-l border-line bg-panel lg:flex",
            subagent ? "w-[30rem]" : "w-80 overflow-auto p-4",
          )}
        >
          {subagent ? (
            <SubagentPanel sessionId={session.id} agentId={subagent} run={openRun} onClose={() => setSubagent(null)} />
          ) : (
            <SessionInfo
              session={session}
              sessions={list.data?.sessions ?? []}
              subruns={subruns}
              worktree={worktree}
              projectId={projectId}
              place={place}
              machine={session.machine}
              onOpenSubagent={setSubagent}
            />
          )}
        </aside>
      </div>
      {subagent && (
        <div className="fixed inset-0 z-40 flex flex-col bg-bg lg:hidden" role="dialog" aria-modal="true" aria-label="Sub-agent">
          <SubagentPanel sessionId={session.id} agentId={subagent} run={openRun} onClose={() => setSubagent(null)} />
        </div>
      )}

      <Dialog open={infoOpen} onClose={() => setInfoOpen(false)} title="Session details">
        <SessionInfo
          session={session}
          sessions={list.data?.sessions ?? []}
          subruns={subruns}
          worktree={worktree}
          projectId={projectId}
          place={place}
          machine={session.machine}
          onOpenSubagent={(id) => {
            setInfoOpen(false);
            setSubagent(id);
          }}
        />
        {!noTerminal && (
          <div className="mt-4">
            <SshHint command={session.attach_command} />
          </div>
        )}
      </Dialog>
      <ForkDialog
        open={forking}
        onClose={() => setForking(false)}
        session={session}
        worktrees={worktrees.data ?? []}
        onForked={(forked) => {
          if (place.kind === "plugin") void navigate({ to: "/marketplace/develop/$collection/$plugin/sessions/$sessionId", params: { collection: place.collection, plugin: place.plugin, sessionId: forked.id } });
          else void navigate({ to: "/p/$projectId/sessions/$sessionId", params: { projectId, sessionId: forked.id } });
        }}
      />
    </div>
  );
}

/** An element's width, following resizes (window, side panel). */
function useWidth(el: HTMLElement | null) {
  const [width, setWidth] = useState(0);
  useEffect(() => {
    if (!el) return;
    const observer = new ResizeObserver(([entry]) => setWidth(entry?.contentRect.width ?? 0));
    observer.observe(el);

    return () => observer.disconnect();
  }, [el]);

  return width;
}

function ViewButton({
  active,
  label,
  children,
  ...props
}: {
  active: boolean;
  label: string;
  children: React.ReactNode;
  onClick: () => void;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      {...props}
      className={clsx(
        "flex min-h-8 items-center gap-1.5 rounded-md px-2.5 text-[12.5px] disabled:opacity-40 max-sm:min-h-10 max-sm:min-w-11 max-sm:justify-center",
        active ? "bg-surface-2 text-fg" : "text-subtle hover:text-fg",
      )}
    >
      {children}
      {/* On a phone the icons alone: the header is one row there. */}
      <span className="max-sm:sr-only">{label}</span>
    </button>
  );
}

function SubagentPanel({
  sessionId,
  agentId,
  run,
  onClose,
}: {
  sessionId: string;
  agentId: string;
  run?: Subrun;
  onClose: () => void;
}) {
  const running = run ? run.ended_at === null : false;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex items-start gap-2 border-b border-line px-4 py-3">
        <Bot size={16} className="mt-0.5 shrink-0 text-accent" aria-hidden="true" />
        <div className="min-w-0 flex-1">
          <p className="flex items-center gap-1.5 font-medium">
            {run?.agent_type ?? "Sub-agent"}
            {run && (
              <span className="text-[12px] font-normal text-subtle">
                <StateDot state={running ? "working" : "exited"} className="mr-1" />
                {running ? stateLabel.working : `done ${ago(run.ended_at!)}`}
              </span>
            )}
          </p>
          {run?.description && <p className="truncate text-[12px] text-subtle">{run.description}</p>}
        </div>
        <Button variant="ghost" aria-label="Close sub-agent" onClick={onClose} className="px-2">
          <X size={16} aria-hidden="true" />
        </Button>
      </header>
      <ChatView
        sessionId={sessionId}
        agent={agentId}
        live={running}
        className="flex-1"
        empty="The sub-agent has not written anything yet."
      />
    </div>
  );
}

function PromptComposer({ session, usage }: { session: AgentSession; usage: AgentUsage | null | undefined }) {
  const { id: sessionId, project_id: projectId } = session;
  const waiting = session.state === "waiting";
  const send = useSendPrompt();
  const [text, setText] = useState("");
  const [preview, setPreview] = useState(false);
  const files = useAttachments(projectId);
  const ready = (text.trim() || files.ids.length > 0) && !files.blocked;

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!ready) return;
    send.mutate(
      { id: sessionId, text, attachments: files.ids },
      {
        onSuccess: () => {
          setText("");
          setPreview(false);
          files.clear();
        },
      },
    );
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-2" {...files.dropProps}>
      <ErrorText error={send.error} />
      <div
        className={clsx(
          "flex flex-col rounded-xl border bg-surface p-1.5 focus-within:border-accent focus-within:shadow-[0_0_0_3px_#ff7a2f33]",
          files.dragging ? "border-accent" : "border-line-strong",
        )}
      >
        <AttachmentList items={files.items} onRemove={files.remove} className="px-1 pt-0.5 pb-2" />
        <div className="flex items-end gap-2">
        <AttachButton onFiles={files.add} disabled={files.full} />
        <label htmlFor="prompt" className="sr-only">
          Prompt
        </label>
        <PromptField id="prompt" value={text} onChange={setText} onPaste={files.onPaste} placeholder={waiting && !hasNoTerminal(session) ? "Answer here or in the terminal…" : "Send a prompt…"} preview={preview} />
        <PreviewToggle on={preview} onToggle={() => setPreview((v) => !v)} disabled={!preview && !text.trim()} />
        <Button type="submit" variant="primary" aria-label="Send prompt" disabled={send.isPending || !ready} className="size-9 rounded-lg! px-0 max-sm:size-11">
          <Send size={16} aria-hidden="true" />
        </Button>
        </div>
        <div className="flex items-center gap-3 px-0.5 pt-1">
          <ModePicker session={session} />
          <UsageMeters usage={usage} spent={session.spent} />
        </div>
      </div>
    </form>
  );
}

export function SshHint({ command, what = "session" }: { command: string; what?: string }) {
  const [copied, setCopied] = useState(false);

  return (
    <div className="flex flex-wrap items-center gap-2 text-[12px] text-subtle">
      <span>Same {what} over SSH:</span>
      <code className="max-w-full truncate rounded-md border border-line bg-surface px-2 py-1 font-mono text-fg-2">{command}</code>
      <button
        type="button"
        onClick={() => {
          void copyText(command).then((ok) => {
            setCopied(ok);

            if (ok) setTimeout(() => setCopied(false), 1500);
          });
        }}
        className="flex items-center gap-1 rounded px-1.5 py-1 text-accent hover:bg-surface-2"
      >
        {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
        {copied ? "Copied" : "Copy"}
      </button>
    </div>
  );
}

function SessionInfo({
  session,
  sessions,
  subruns,
  worktree,
  projectId,
  place,
  machine,
  onOpenSubagent,
}: {
  session: AgentSession;
  /** The person's runner it runs on; none: one that was removed. */
  machine?: Machine | null;
  sessions: AgentSession[];
  subruns: Subrun[];
  worktree?: WorktreeView;
  projectId: string;
  place: Place;
  onOpenSubagent: (agentId: string) => void;
}) {
  const parent = sessions.find((s) => s.id === session.parent_id);
  const starter = useStarter()(session.started_by);
  const profiles = useQuery(profilesQuery);
  const profileName = profiles.data?.find((p) => p.id === session.profile_id)?.name;
  const children = sessions.filter((s) => s.parent_id === session.id);
  const runs = useMemo(() => subruns.filter((r) => r.session_id === session.id).reverse(), [subruns, session.id]);
  // "Started 3m ago" stays true while the details are open.
  const [, setTick] = useState(0);

  useEffect(() => {
    const timer = setInterval(() => setTick((n) => n + 1), 30_000);

    return () => clearInterval(timer);
  }, []);

  return (
    <div className="flex flex-col gap-6">
      <dl className="grid grid-cols-[88px_1fr] gap-x-3 gap-y-2 text-[12px]">
        {session.role && (
          <>
            <dt className="text-subtle">Role</dt>
            <dd className="truncate font-mono text-fg-2" title="Its part in the task's workflow">
              {capitalize(session.role)}
            </dd>
          </>
        )}
        {session.agent && (
          <>
            <dt className="text-subtle">Agent</dt>
            <dd className="truncate font-mono text-fg-2" title="The library agent it runs as">
              {session.agent}
            </dd>
          </>
        )}
        <dt className="text-subtle">Sandbox</dt>
        <dd className={session.sandboxed ? "text-fg-2" : "text-waiting"} title={sandboxNote(session)}>
          {session.sandboxed ? "Sandboxed" : <>Not sandboxed <span className="text-subtle">· {sandboxReason(session)}</span></>}
        </dd>
        <dt className="text-subtle">Harness</dt>
        <dd className="text-fg-2">{harnessName(session.harness)}</dd>
        {machine && (
          <>
            <dt className="text-subtle">Runs on</dt>
            <dd className="truncate text-fg-2" title="The runner (a machine of its person's) the agent runs on, as them">
              {machine.name}
              {!machine.online && <span className="text-waiting"> · offline</span>}
            </dd>
          </>
        )}
        <dt className="text-subtle">Model</dt>
        <dd className="truncate text-fg-2" title={session.model ?? "The harness's default, until the agent replies"}>
          {session.model ? modelName(session.model) : "default"}
          {session.model && modelName(session.model).toLowerCase() !== session.model.toLowerCase() && (
            <span className="ml-1.5 font-mono text-[11px] text-subtle">{session.model}</span>
          )}
        </dd>
        {session.profile_id && (
          <>
            <dt className="text-subtle">Profile</dt>
            <dd className="truncate text-fg-2">{profileName ?? "deleted"}</dd>
          </>
        )}
        <dt className="text-subtle">Folder</dt>
        <dd className="truncate font-mono text-fg-2" title={worktree?.path}>
          {worktree ? folderName(worktree) : "—"}
        </dd>
        <dt className="text-subtle">Branch</dt>
        <dd className="truncate font-mono text-fg-2">{worktree ? (worktree.branch ?? "detached") : "—"}</dd>
        <dt className="text-subtle">Conversation</dt>
        <dd className="truncate font-mono text-fg-2" title={session.harness_session_id ?? undefined}>
          {session.harness_session_id?.slice(0, 13) ?? "pending"}
        </dd>
        <dt className="text-subtle">Started</dt>
        <dd className="text-fg-2">
          {ago(session.created_at)}
          {starter && <span className="text-subtle"> · by {starter}</span>}
          <span className="inline-flex items-center gap-1 pl-1.5 align-middle">
            <StartedBy session={session} />
          </span>
        </dd>
        {parent && (
          <>
            <dt className="text-subtle">{session.relation === "fork" ? "Forked from" : "Parent"}</dt>
            <dd>
              <SessionLink place={place} projectId={projectId} sessionId={parent.id} className="text-accent">
                #{parent.number} {parent.title}
              </SessionLink>
            </dd>
          </>
        )}
      </dl>

      {children.length > 0 && (
        <section className="flex flex-col gap-1.5">
          <h2 className="text-[11px] tracking-wide text-subtle">FORKS</h2>
          {children.map((c) => (
            <SessionLink
              key={c.id}
              place={place}
              projectId={projectId}
              sessionId={c.id}
              className="flex items-center gap-2 rounded-lg border border-line bg-surface px-2.5 py-2 hover:bg-surface-2"
            >
              <StateDot state={c.state} />
              <span className="font-mono text-[12px] text-subtle">#{c.number}</span>
              <span className="truncate">{c.title}</span>
            </SessionLink>
          ))}
        </section>
      )}

      <section className="flex flex-col gap-1.5">
        <h2 className="text-[11px] tracking-wide text-subtle">SUB-AGENTS</h2>
        {runs.length === 0 && <p className="text-[12px] text-subtle">None so far.</p>}
        {runs.map((r) => (
          <button
            type="button"
            key={r.id}
            onClick={() => onOpenSubagent(r.agent_id)}
            title="Show what the sub-agent does"
            className="flex items-start gap-2 rounded-lg border border-line bg-surface px-2.5 py-2 text-left text-[12px] hover:bg-surface-2"
          >
            <Bot size={14} className="mt-0.5 shrink-0 text-subtle" aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <p className="flex items-center gap-1.5 text-fg-2">
                <StateDot state={r.ended_at === null ? "working" : "exited"} />
                {r.agent_type ?? "sub-agent"}
                <span className="text-subtle">· {r.ended_at === null ? stateLabel.working : `done ${ago(r.ended_at)}`}</span>
              </p>
              {r.description && <p className="mt-0.5 truncate text-subtle">{r.description}</p>}
            </div>
          </button>
        ))}
      </section>
    </div>
  );
}

function ForkDialog({
  open,
  onClose,
  session,
  worktrees,
  onForked,
}: {
  open: boolean;
  onClose: () => void;
  session: AgentSession;
  worktrees: WorktreeView[];
  onForked: (s: AgentSession) => void;
}) {
  const fork = useForkSession();
  const [prompt, setPrompt] = useState("");
  const [worktree, setWorktree] = useState(session.worktree_id);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    fork.mutate(
      { id: session.id, prompt: prompt || undefined, worktree_id: worktree },
      {
        onSuccess: (forked) => {
          setPrompt("");
          onClose();
          onForked(forked);
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title={`Fork #${session.number}`}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <p className="text-subtle">The fork starts with this session's full conversation and then goes its own way.</p>
        <Field label="Worktree" htmlFor="fork-wt" hint="Fork into another worktree to try an alternative without touching this one's files.">
          <Select id="fork-wt" value={worktree} onChange={(e) => setWorktree(e.target.value)}>
            {worktrees.map((wt) => (
              <option key={wt.id} value={wt.id}>
                {worktreeLabel(wt)}
                {wt.id === session.worktree_id ? " (same)" : ""}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="First prompt (optional)" htmlFor="fork-prompt">
          <Textarea id="fork-prompt" rows={4} value={prompt} onChange={(e) => setPrompt(e.target.value)} />
        </Field>
        <ErrorText error={fork.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={fork.isPending}>
            Fork session
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** The turn stopped short, as its harness reported: a usage limit, cut off at the output limit, or a failed model call (pi's and omp's adapters say the last two). */
function endedBadly(s: AgentSession): boolean {
  if (s.state !== "waiting") return false;

  if (s.activity?.startsWith("Usage limit reached")) return true;

  return !!(s.activity?.startsWith("Cut off") || s.activity?.startsWith("The model call failed"));
}

/** The agent waits for you rather than continuing when its usage limit resets. */
function CancelResumeButton({ session }: { session: AgentSession }) {
  const cancel = useCancelResume();

  return (
    <>
      {cancel.error && (
        <span role="alert" className="text-[12px] text-danger">
          {cancel.error.message}
        </span>
      )}
      <Button disabled={cancel.isPending} onClick={() => cancel.mutate(session.id)}>
        Don't continue
      </Button>
    </>
  );
}

/** Asks the agent to pick up where it stopped. */
function ContinueButton({ session, label = "Continue" }: { session: AgentSession; label?: string }) {
  const send = useSendPrompt();

  return (
    <>
      {send.error && (
        <span role="alert" className="text-[12px] text-danger">
          {send.error.message}
        </span>
      )}
      <Button disabled={send.isPending} onClick={() => send.mutate({ id: session.id, text: "Continue" })}>
        <Play size={14} aria-hidden="true" /> {label}
      </Button>
    </>
  );
}

/** The turn has shown no sign of progress for a while: maybe stuck, maybe busy with something quiet. */
function QuietBanner({ session, onTerminal }: { session: AgentSession; onTerminal?: () => void }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);

    return () => clearInterval(timer);
  }, []);
  const minutes = quietMinutes(session, now);

  return (
    <div role="status" className="flex flex-wrap items-center gap-2 rounded-lg bg-waiting-soft px-3 py-2 text-[#f5d59a]">
      <span className="min-w-0 flex-1">
        <span className="font-medium text-waiting">No sign of progress for {minutes} min.</span> It may be stuck, or running
        something long and quiet{session.activity ? ` (${session.activity})` : ""}.
      </span>
      {onTerminal && (
        <Button onClick={onTerminal}>
          <SquareTerminal size={14} aria-hidden="true" /> Look at the terminal
        </Button>
      )}
    </div>
  );
}

/** How the agent ended: its exit code and the last it printed, open when it failed. */
function ExitNotice({ exit }: { exit: SessionExit }) {
  const failed = exit.code !== 0;

  return (
    <details open={failed} className="rounded-lg border border-line bg-surface-2 px-3 py-2 text-[13px]" role="status">
      <summary className={clsx("cursor-pointer", failed ? "text-danger" : "text-fg-2")}>
        {failed ? `The agent stopped with exit code ${exit.code}` : "The agent ended normally"}
        {exit.output ? " — its last output:" : "."}
      </summary>
      {exit.output && (
        <pre className="mt-2 max-h-60 overflow-auto rounded-md bg-[#0d0c0a] p-2.5 font-mono text-[11.5px] whitespace-pre-wrap text-fg-2">
          {exit.output}
        </pre>
      )}
    </details>
  );
}

/** Whether this person said they know whose agent a session is (kept for the browser; asked again elsewhere). */
function useUnlocked(sessionId: string): [boolean, () => void] {
  const key = `stithy.typing.${sessionId}`;

  const [unlocked, setUnlocked] = useState(() => {
    try {
      return localStorage.getItem(key) === "1";
    } catch {
      return false;
    }
  });

  const unlock = () => {
    setUnlocked(true);

    try {
      localStorage.setItem(key, "1");
    } catch {
      // Not kept: asked again next time.
    }
  };

  return [unlocked, unlock];
}

/** Before typing into someone else's agent: whose it is, and that what you type goes to it as theirs. */
function TheirAgent({ name, machine, onUnlock }: { name: string; machine?: string; onUnlock: () => void }) {
  return (
    <div role="group" aria-label="Someone else's agent" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line bg-surface px-3 py-2.5 text-[13px]">
      <p className="min-w-48 flex-1 text-fg-2">
        <span className="font-medium text-fg">{name}&apos;s agent.</span> What you type goes to it, and it acts as {name}
        {machine ? ` on ${machine}` : ""}.
      </p>
      <Button onClick={onUnlock}>Type into it</Button>
    </div>
  );
}
