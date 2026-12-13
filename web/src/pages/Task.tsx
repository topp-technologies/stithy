import { useCallback, useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowRightLeft, ChevronDown, Ellipsis, Pencil, Plus, SendHorizontal, ShieldCheck, Sparkles, SquareTerminal, Trash2 } from "lucide-react";

import { statusNote } from "../agents";
import type { AgentSession, AgentSpec, HarnessId, PluginView, Profile, ProjectWorkflow, Task, TaskButton, Workflow, WorkflowState } from "../api";
import { BackButton } from "../components/BackButton";
import { WorkflowMark, workflowColor } from "../components/WorkflowTag";
import { ScrollRow } from "../components/ScrollRow";
import { ChangesView } from "../components/ChangesView";
import { Dialog } from "../components/Dialog";
import { AgentPicker, agentHint } from "../components/AgentPicker";
import { Dropdown } from "../components/Dropdown";
import { AgentQuestion } from "../components/AgentQuestion";
import { AssistantChat } from "../components/AssistantChat";
import { PullRequestComments } from "../components/PullRequestComments";
import { TaskCommits, takesWorkOn, useNothingChanged } from "../components/TaskCommits";
import { PartOf, SubTasks } from "../components/SubTasks";
import { TaskFiles } from "../components/TaskFiles";
import { TaskState } from "../components/TaskState";
import { Markdown } from "../components/Markdown";
import { ModeSelect } from "../components/ModePicker";
import { ModelPicker } from "../components/ModelPicker";
import { ProfilePicker, profileModelHint } from "../components/ProfilePicker";
import { StateDot, stateLabel } from "../components/StateDot";
import { ButtonDialog, describeActions } from "../components/ButtonDialog";
import { TaskHoldsBanner } from "../components/Holds";
import { LabelEditor } from "../components/Labels";
import { TaskLinks } from "../components/Links";
import { harnessAndModel, useActorName } from "../models";
import { TaskWorktreeDialog } from "../components/WorktreeChoice";
import { Button, ErrorText, Field, Input, Select, Textarea, TitleText, ago } from "../components/ui";
import { lineDiff } from "../lineDiff";
import { folderName, taskBranchName, worktreeLabel } from "../worktree";
import {
  boardQuery,
  sessionsQuery,
  taskDocumentQuery,
  taskFilesQuery,
  markTaskSeen,
  taskQuery,
  taskStoryQuery,
  taskUsageQuery,
  useAddNote,
  useDeleteTask,
  useMoveTask,
  usePressButton,
  useSaveDocument,
  useSwitchWorkflow,
  useStartTaskSession,
  useUpdateTask,
  worktreesQuery,
  useOpenTerminal,
} from "../queries";
import { harnessName, preferredHarness, useHarnesses, harnessOf } from "../harness";
import { formatCost, usageDetail } from "../usage";
import { ConfirmDelete, sessionsLine } from "../components/ConfirmDelete";
import { taskWorkflow, taskWorkflowOf } from "../workflows";
import { sessionQuery } from "../auth";
import { PluginBadge } from "../components/PluginBadge";
import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { usePluginViews, viewKey } from "../views";
import { waitsForReviewers } from "../turn";
import { AssigneePicker } from "../components/Assignee";
import { UpstreamHeld } from "../components/UpstreamHeld";
import { RunningCommands } from "../components/RunningCommands";
import { TaskTerminals } from "../components/TaskTerminals";

import type { TaskView } from "../router";
import { capitalize, sessionName } from "../sessionName";
import { Entry } from "./task/Entry";
import { Outputs } from "./task/Outputs";
import { Story } from "./task/Story";
import { NoRunnerNotice } from "../components/NoRunner";
import { NoHarness } from "../components/NoHarness";
import { startsAsChat } from "../modes";

const route = getRouteApi("/app/p/$projectId/tasks/$taskId");

export function TaskPage() {
  const { projectId, taskId } = route.useParams();
  const search = route.useSearch();

  return <TaskScreen projectId={projectId} taskId={taskId} search={search} />;
}

/** What the task's route says: which task, and what its middle shows. */
export interface TaskPlace {
  projectId: string;
  taskId: string;
  search: { at?: string; view?: TaskView };
}

/** The task page; also behind an agent's panel opened from it, on wide screens. */
export function TaskScreen({ projectId, taskId, search }: TaskPlace) {
  const task = useQuery(taskQuery(taskId));
  const board = useQuery(boardQuery(projectId));
  const story = useQuery(taskStoryQuery(taskId));
  const run = usePressButton();
  const move = useMoveTask();
  const remove = useDeleteTask(projectId);
  const openTerminal = useOpenTerminal(taskId);
  const projectSessions = useQuery(sessionsQuery(projectId));
  const [deleting, setDeleting] = useState(false);
  const navigate = useNavigate();
  // Back goes to the board as it was left: its workflow filter stays the one chosen there.
  const toBoard = useCallback(() => void navigate({ to: "/p/$projectId/board", params: { projectId } }), [navigate, projectId]);


  const startTerminal = (sandboxed: boolean) =>
    openTerminal.mutate(sandboxed, {
      onSuccess: (terminal) =>
        void navigate({
          to: "/p/$projectId/tasks/$taskId/terminals/$terminalId",
          params: { projectId, taskId, terminalId: terminal.id },
        }),
    });

  const [pending, setPending] = useState<TaskButton | null>(null);
  const [editing, setEditing] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [startOpen, setStartOpen] = useState(false);
  const [newDoc, setNewDoc] = useState(false);

  // What the middle shows: a timeline entry, else a view; the overview by default.
  const view: TaskView = search.view ?? "overview";
  const pluginTabs = usePluginViews(projectId, "task");
  // Plugins' sections of the details (Budget, Knowledge), below Stithy's own.
  const detailViews = usePluginViews(projectId, "task_details");
  // What was learned on the task, for its tab's count.

  // Switching views replaces the history entry; opening a timeline entry adds one, so Back closes it.
  const go = useCallback(
    (next: { view?: TaskView; at?: string }, push = false) =>
      void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId }, search: next, replace: !push }),
    [navigate, projectId, taskId],
  );

  // When the user last looked, as of opening the page: later visits count from now.
  const seen = useRef<{ task: string; at: number | null } | null>(null);
  useEffect(() => {
    if (!story.data || seen.current?.task === taskId) return;
    seen.current = { task: taskId, at: story.data.last_seen };
    void markTaskSeen(taskId).catch(() => {});
  }, [story.data, taskId]);
  // Leaving counts as having looked, too.
  useEffect(() => () => void markTaskSeen(taskId).catch(() => {}), [taskId]);
  // The phone board opens on this task's column when the user goes back.
  const lastSeen = seen.current?.task === taskId ? seen.current.at : (story.data?.last_seen ?? null);

  // The page's width, for the views that have a column of their own when wide.
  const [width, setWidth] = useState(0);
  const observer = useRef<ResizeObserver | null>(null);

  const page = useCallback((el: HTMLDivElement | null) => {
    observer.current?.disconnect();

    if (!el) return;
    observer.current = new ResizeObserver(() => setWidth(el.offsetWidth));
    observer.current.observe(el);
  }, []);

  if (task.error) return <div className="p-6"><ErrorText error={task.error} /></div>;

  if (!task.data) return <div className="p-6 text-subtle">Loading…</div>;
  const t = task.data;
  const entries = story.data?.entries ?? [];
  const entry = search.at ? entries.find((e) => e.id === search.at) : undefined;
  // The task's own workflow (a project may have several).
  const flow = board.data ? taskWorkflow(board.data, t) : undefined;
  const states = flow?.states ?? [];
  const otherWorkflows = board.data ? board.data.workflows.filter((w) => w.id !== taskWorkflowOf(board.data!, t)?.id) : [];
  // Only the buttons that are the user's to press: while agents decide (an AI review), none.
  const own = t.buttons.filter((b) => b.by !== "agents");
  const has = (name: string) => t.documents.some((d) => d.name === name);

  // What the user decides on, first on the overview: the plan while planning; the agent's summary of
  // what it did while the task waits for the user further on (a review), so it isn't only a chip in the timeline.
  // Checking the commits before a push: what goes out, the pull request's text, not the builder's summary.
  const checking = t.stage === "commits";
  // Its pull request is open and nothing is yours to press: its reviewers have the turn (as on the board).
  const reviewers = !!flow && own.length === 0 && waitsForReviewers(flow, t.state, t.stage);

  const decideOn =
    has("plan") && t.state.includes("plan")
      ? "plan"
      : ((checking && own.length > 0) || reviewers) && has("pull_request")
        ? "pull_request"
        : has("summary") && own.length > 0 && t.state !== flow?.initial
          ? "summary"
          : null;

  const decideTitle = decideOn === "summary" ? "The agent's summary" : decideOn === "pull_request" ? "The pull request's text" : `The ${decideOn}`;

  const press = (button: TaskButton) => {
    if (button.input || button.steps.length > 0) setPending(button);
    else run.mutate({ taskId: t.id, button: button.id });
  };

  // Like a drop on the board: a button that moves there is pressed, otherwise the task just moves.
  const moveTo = (state: string) => {
    const button = own.find((b) => b.to === state);

    if (button) press(button);
    else move.mutate({ id: t.id, state });
  };

  // The way forward is the primary: the last button that moves the task on and asks for nothing
  // (feedback means going back). Without one, none is: a branch's move doesn't make a button the way on.
  const moving = (b: TaskButton) => !!b.to && b.to !== t.state;
  const forward = own.findLastIndex((b) => !b.input && moving(b));
  const primary = forward >= 0 ? forward : own.findLastIndex(moving);

  const buttons = own.map((b, i) => (
    <Button
      key={b.id}
      variant={i === primary ? "primary" : "secondary"}
      onClick={() => press(b)}
      disabled={run.isPending}
      title={describeActions(b, states.find((s) => s.id === b.to)?.name) ?? undefined}
      className="shrink-0"
    >
      {b.label}
    </Button>
  ));

  const deleteTask = () => {
    remove.reset();
    setEditing(false);
    setDeleting(true);
  };

  const taskSessions = (projectSessions.data?.sessions ?? []).filter((s) => s.task_id === t.id);
  // An entry keeps the view it was opened from: closing it goes back there (the timeline on a phone).
  const from = search.view && search.view !== "overview" ? { view: search.view } : {};
  const select = (id: string | null) => go(id ? { at: id, ...from } : from, !!id && !search.at);

  const details = (
    <>
      <TaskLinks task={t} />
      <TaskLabels task={t} projectId={projectId} />
      <TaskSessions projectId={projectId} task={t} onStart={() => setStartOpen(true)} />
      {detailViews.map((v) => (
        <PluginDetails key={viewKey(v)} view={v} projectId={projectId} taskId={t.id} />
      ))}
    </>
  );

  // The timeline names states of workflows the task was in before, too.
  const namedStates = [...states, ...(board.data?.workflows.flatMap((w) => w.workflow.states) ?? [])].filter(
    (st, i, all) => all.findIndex((o) => o.id === st.id) === i,
  );

  const storyProps = {
    projectId,
    entries,
    states: namedStates,
    currentState: t.state,
    lastSeen,
    selected: entry?.id ?? null,
    onSelect: select,
  };

  // The timeline and the details have columns of their own on wide pages:
  // their views show the overview there (e.g. a link opened on a wider screen).
  const rem = 16;
  const ownColumn = (view === "timeline" && width >= 56 * rem) || (view === "details" && width >= 72 * rem);
  const pluginTab = pluginTabs.find((v) => view === `plugin:${viewKey(v)}`);
  // A plugin's tab that is gone (removed, turned off): the overview.
  const shownView = entry ? null : ownColumn || (view.startsWith("plugin:") && !pluginTab) ? "overview" : view;

  return (
    // A container: the columns fold away as the page gets narrower.
    <div ref={page} className="@container flex h-full min-h-0 flex-col">
      <header className="flex min-h-13 items-center gap-x-3 border-b max-sm:gap-x-2 border-line px-3 py-2 sm:px-5">
        <BackButton up={toBoard} />
        {/* The title takes the room the buttons leave. */}
        {/* On a phone the number and title (two lines at most) above, the column on a line below. */}
        <div className="flex min-w-24 flex-1 items-center gap-2.5 max-sm:flex-wrap max-sm:gap-y-1">
          <span className="font-mono text-[12px] text-subtle max-sm:hidden">
            #{t.number}
            {t.source !== "manual" && t.external_ref ? ` · imported from ${t.external_ref}` : ""}
          </span>
          <h1 className="min-w-0 font-semibold sm:truncate max-sm:line-clamp-2 max-sm:basis-full max-sm:text-[14.5px] max-sm:leading-snug">
            <span className="font-mono text-[12.5px] font-normal text-subtle sm:hidden">#{t.number} </span>
            <span>
              <TitleText text={t.title} />
            </span>
          </h1>
          {flow && (
            <TaskState
              states={flow.states}
              state={t.state}
              stage={t.stage}
              onMove={flow.free_moves ? moveTo : undefined}
              disabled={move.isPending}
            />
          )}
          {flow && otherWorkflows.length > 0 && (
            <span className="shrink-0 truncate text-[12px] text-subtle max-sm:hidden" title="The workflow it follows">
              in {flow.name}
            </span>
          )}
        </div>
        <AssigneePicker task={t} className="shrink-0 max-sm:hidden" />
        <AssigneePicker task={t} compact className="shrink-0 sm:hidden" />
        {own.length > 0 && (
          <div role="toolbar" aria-label="Task actions" className="flex min-w-0 items-center gap-1.5 overflow-x-auto max-sm:hidden">
            {buttons}
          </div>
        )}
        <TaskMenu
          onTerminal={() => !openTerminal.isPending && startTerminal(false)}
          onSandboxTerminal={t.terminal_sandbox ? () => startTerminal(true) : undefined}
          onEdit={() => setEditing(true)}
          onSwitch={otherWorkflows.length > 0 ? () => setSwitching(true) : undefined}
          onDelete={deleteTask}
        />
      </header>
      {/* The step is the agents' (an AI review), but none runs: no button would ever come. */}
      {own.length === 0 && t.buttons.length > 0 && projectSessions.isSuccess && !taskSessions.some((s) => s.state !== "exited" && s.role !== "assistant") && (
        <p role="status" className="border-b border-line bg-waiting-soft px-3 py-2 text-[13px] text-[#f5d59a] sm:px-5">
          This step is for the agents ({t.buttons.map((b) => `“${b.label}”`).join(" or ")}), but none of the task's agents is running. Resume
          one from Sessions, or move the task on with its state at the top.
        </p>
      )}
      <TaskHoldsBanner task={t} />
      <AgentQuestion projectId={projectId} task={t} />
      <RunningCommands task={t} />
      <TaskTerminals projectId={projectId} task={t} />
      {(run.error || move.error || openTerminal.error) && (
        <div className="px-3 pt-3 sm:px-5">
          <ErrorText
            error={run.error ?? move.error ?? openTerminal.error}
            busy={run.isPending || move.isPending}
            // A project owner's "Move anyway": the same press or move, past the gates.
            onForce={() => {
              if (run.error && run.variables) run.mutate({ ...run.variables, past_gates: true });
              else if (move.error && move.variables) move.mutate({ ...move.variables, past_gates: true });
            }}
            onDismiss={() => {
              run.reset();
              move.reset();
            }}
          />
        </div>
      )}

      <div className="flex min-h-0 flex-1">
        <Story {...storyProps} className="w-[340px] shrink-0 border-r border-line bg-rail @max-4xl:hidden" />
        <section className="flex min-w-0 flex-1 flex-col">
          {entry ? (
            <Entry
              projectId={projectId}
              task={t}
              entry={entry}
              entries={entries}
              onSelect={select}
              back={search.view === "timeline" ? "the timeline" : search.view === "outputs" ? "the outputs" : "overview"}
              onOpenChanges={() => go({ view: "changes" })}
            />
          ) : (
            <>
              {/* On a phone the tabs scroll: faded edges say so, and the open one is in view. */}
              <div className="flex shrink-0 items-center border-b border-line">
              <ScrollRow current={shownView} role="tablist" aria-label="Task views" className="flex min-w-0 flex-1 gap-1 overflow-x-auto [scrollbar-width:none] px-3 sm:px-5">
                <span className="@min-4xl:hidden">
                  <TabButton active={shownView === "timeline"} onClick={() => go({ view: "timeline" })}>
                    Timeline
                  </TabButton>
                </span>
                <TabButton active={shownView === "overview"} onClick={() => go({})}>
                  Overview
                </TabButton>
                {t.worktree_id && (
                  <TabButton active={shownView === "changes"} onClick={() => go({ view: "changes" })}>
                    Changes
                  </TabButton>
                )}
                <TabButton active={shownView === "outputs"} onClick={() => go({ view: "outputs" })}>
                  Outputs
                </TabButton>
                <TabButton active={shownView === "assistant"} onClick={() => go({ view: "assistant" })}>
                  {/* On a phone the icon alone, so the tabs after it are in sight too. */}
                  <Sparkles size={14} aria-hidden="true" /> <span className="max-sm:sr-only">Assistant</span>
                </TabButton>
                {pluginTabs.map((v) => (
                  <TabButton key={viewKey(v)} active={shownView === `plugin:${viewKey(v)}`} onClick={() => go({ view: `plugin:${viewKey(v)}` })}>
                    {v.view.name} <PluginBadge view={v} projectId={projectId} taskId={t.id} />
                  </TabButton>
                ))}
                <span className="@min-6xl:hidden">
                  <TabButton active={shownView === "details"} onClick={() => go({ view: "details" })}>
                    Details
                  </TabButton>
                </span>
                <button
                  type="button"
                  aria-label="New document"
                  title="New document"
                  onClick={() => setNewDoc(true)}
                  className="ml-auto flex min-h-10 items-center px-2 text-subtle hover:text-fg"
                >
                  <Plus size={15} aria-hidden="true" />
                </button>
              </ScrollRow>
              {pluginTab && <PluginAbout view={pluginTab} className="mr-2 sm:mr-4" />}
              </div>
              {shownView === "timeline" ? (
                <Story {...storyProps} className="min-h-0 flex-1" />
              ) : shownView === "assistant" ? (
                <AssistantChat projectId={projectId} task={t} className="flex-1" />
              ) : shownView === "changes" && t.worktree_id ? (
                <ChangesView projectId={projectId} worktreeId={t.worktree_id} className="flex-1" />
              ) : shownView === "outputs" ? (
                <div className="min-h-0 flex-1 overflow-auto p-4 sm:p-6">
                  <Outputs projectId={projectId} taskId={t.id} entries={entries} onSelect={select} />
                </div>
              ) : pluginTab ? (
                <PluginFrame key={viewKey(pluginTab)} view={pluginTab} projectId={projectId} taskId={t.id} onBack={() => go({})} backLabel="Back to the overview" className="min-h-0 flex-1" />
              ) : shownView === "details" ? (
                <div className="min-h-0 flex-1 overflow-auto p-4">{details}</div>
              ) : (
                <div className="min-h-0 flex-1 overflow-auto">
                  <div className="mx-auto w-full max-w-4xl p-4 sm:p-6">
                    <div className="flex flex-col gap-6">
                      {reviewers && (
                        <p role="status" className="flex items-center gap-2 rounded-lg border border-line bg-surface px-3.5 py-2.5 text-[13.5px] text-fg-2">
                          <span className="size-2 shrink-0 rounded-full bg-waiting" aria-hidden="true" />
                          Waits for the pull request's reviewers: their comments, an approval or the merge move it on.
                        </p>
                      )}
                      <YourStep task={t} flow={flow} own={own} sessions={taskSessions} decides={decideOn ? decideTitle : null} />
                      <WorkingNow projectId={projectId} sessions={taskSessions} />
                      <NothingToReview
                        projectId={projectId}
                        task={t}
                        // Only where a button takes the work on (Accept, Push): at Plan review an empty branch is expected.
                        waits={own.some((b) => b.to !== t.state && takesWorkOn(flow, b.to))}
                        // Unless a button of yours goes there already (Accept → Done).
                        // Moved there by hand, where the workflow allows it.
                        last={own.some((b) => b.to === flow?.states.at(-1)?.id) || !flow?.free_moves ? undefined : flow.states.at(-1)}
                        onMove={moveTo}
                      />
                      {checking && t.worktree_id && (
                        <TaskCommits projectId={projectId} worktreeId={t.worktree_id} checking onOpenChanges={() => go({ view: "changes" })} />
                      )}
                      {decideOn && (
                        <section aria-label={decideTitle} className="flex flex-col gap-2">
                          <h2 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle uppercase">{decideTitle}</h2>
                          <DocumentView projectId={projectId} taskId={t.id} name={decideOn} />
                        </section>
                      )}
                      <PartOf projectId={projectId} parent={t.parent} />
                      <UpstreamHeld task={t} />
                      <TaskFiles
                        projectId={projectId}
                        taskId={t.id}
                        heading={<h2 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">THE TASK</h2>}
                      >
                        <EditableBox label="Edit task" onEdit={() => setEditing(true)}>
                          {t.description.trim() ? (
                            <Markdown>{t.description}</Markdown>
                          ) : (
                            <p className="text-subtle">
                              No description.{" "}
                              <button type="button" className="text-accent" onClick={() => setEditing(true)}>
                                Add one
                              </button>
                            </p>
                          )}
                        </EditableBox>
                      </TaskFiles>
                      <PullRequestComments task={t} />
                      {!checking && t.worktree_id && (
                        <TaskCommits projectId={projectId} worktreeId={t.worktree_id} checking={false} onOpenChanges={() => go({ view: "changes" })} />
                      )}
                      <SubTasks projectId={projectId} tasks={t.sub_tasks} />
                      <NoteForm taskId={t.id} />
                    </div>
                  </div>
                </div>
              )}
            </>
          )}
        </section>
        <aside aria-label="Details" className="w-[280px] shrink-0 overflow-auto border-l border-line bg-panel p-4 @max-6xl:hidden">
          {details}
        </aside>
      </div>
      {own.length > 0 && (
        <div
          role="toolbar"
          aria-label="Task actions"
          data-bottom-bar
          className="grid shrink-0 auto-cols-fr grid-flow-col gap-2 border-t border-line bg-rail px-3 pt-2.5 pb-[calc(env(safe-area-inset-bottom)+10px)] sm:hidden [&>button]:min-h-12"
        >
          {buttons}
        </div>
      )}

      <ButtonDialog taskId={t.id} button={pending} onClose={() => setPending(null)} />
      <SwitchWorkflowDialog
        open={switching}
        onClose={() => setSwitching(false)}
        task={t}
        workflows={otherWorkflows}
        all={board.data?.workflows ?? []}
        current={flow?.name}
        running={taskSessions.filter((s) => s.state !== "exited").length}
      />
      <ConfirmDelete
        open={deleting}
        title={`Delete task #${t.number}?`}
        goes={["its documents, notes, files and activity", sessionsLine(taskSessions)].filter((x) => x !== null)}
        stays={t.worktree_id ? "Its worktree and branch stay on disk." : undefined}
        confirm="Delete task"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate(t.id, { onSuccess: toBoard })}
        onClose={() => setDeleting(false)}
      />
      <EditTaskDialog
        open={editing}
        onClose={() => setEditing(false)}
        id={t.id}
        title={t.title}
        description={t.description}
        deleteError={null}
        onDelete={deleteTask}
      />
      <StartSessionDialog
        open={startOpen}
        onClose={() => setStartOpen(false)}
        projectId={projectId}
        taskId={t.id}
        worktreeId={t.worktree_id}
        // Waiting in the first column of a workflow that moves freely (Simple kanban): work starting moves it on.
        moveOn={flow?.free_moves && t.state === flow.initial ? flow.states[flow.states.findIndex((s) => s.id === flow.initial) + 1] : undefined}
      />
      <NewDocumentDialog open={newDoc} onClose={() => setNewDoc(false)} taskId={t.id} onCreated={() => go({})} />
    </div>
  );
}

/** A text box with its edit button floating in the top right corner. */
function EditableBox({ label, onEdit, children }: { label: string; onEdit: () => void; children: React.ReactNode }) {
  return (
    <article className="relative rounded-xl border border-line bg-[#1b1813] p-5 pr-12 sm:p-6 sm:pr-14">
      <button
        type="button"
        aria-label={label}
        title={label}
        onClick={onEdit}
        className="absolute top-2 right-2 flex size-9 items-center justify-center rounded-lg text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-11"
      >
        <Pencil size={15} aria-hidden="true" />
      </button>
      {children}
    </article>
  );
}

function TabButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={`flex min-h-10 shrink-0 items-center gap-1.5 border-b-2 px-3 ${active ? "border-accent text-fg" : "border-transparent text-subtle hover:text-fg"}`}
    >
      {children}
    </button>
  );
}

/** `at`: the version to show first (the latest when left out). */
export function DocumentView({ projectId, taskId, name, at }: { projectId: string; taskId: string; name: string; at?: number }) {
  const latest = useQuery(taskDocumentQuery(taskId, name));
  const actorName = useActorName(projectId);
  const [version, setVersion] = useState<number | undefined>(at);
  const shown = useQuery({ ...taskDocumentQuery(taskId, name, version), enabled: version !== undefined });
  const save = useSaveDocument(taskId);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  useEffect(() => setVersion(at !== undefined && at !== latest.data?.version ? at : undefined), [name, at, latest.data?.version]);
  // Comparing shows what changed since the version before the one shown.
  const [compare, setCompare] = useState(false);
  const previousVersion = (version ?? latest.data?.version ?? 1) - 1;

  const previous = useQuery({
    ...taskDocumentQuery(taskId, name, previousVersion),
    enabled: compare && previousVersion >= 1,
  });

  const doc = version !== undefined ? shown.data : latest.data;

  if (latest.error) return <ErrorText error={latest.error} />;

  if (!doc || !latest.data) return <p className="text-subtle">Loading…</p>;
  const versions = Array.from({ length: latest.data.version }, (_, i) => latest.data.version - i);

  if (editing) {
    const submit = (e: FormEvent) => {
      e.preventDefault();
      save.mutate({ name, content: draft }, { onSuccess: () => setEditing(false) });
    };

    return (
      <form onSubmit={submit} className="flex flex-col gap-3">
        <Textarea rows={22} value={draft} onChange={(e) => setDraft(e.target.value)} className="font-mono text-[12.5px]" aria-label={`Edit ${name}`} />
        <ErrorText error={save.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={() => setEditing(false)}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save as v{latest.data.version + 1}
          </Button>
        </div>
      </form>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2 text-[12px] text-subtle">
        <Dropdown
          aria-label="Version"
          value={String(doc.version)}
          options={versions.map((v) => ({ value: String(v), label: `v${v}${v === latest.data.version ? " (latest)" : ""}` }))}
          onChange={(v) => setVersion(Number(v) === latest.data.version ? undefined : Number(v))}
          className="flex h-8 items-center gap-1.5 rounded-md border border-line-strong bg-surface px-2 text-fg-2 hover:border-[#4a4136]"
        >
          v{doc.version}
          {doc.version === latest.data.version ? " (latest)" : ""}
          <ChevronDown size={13} aria-hidden="true" className="text-subtle" />
        </Dropdown>
        <span>
          by {actorName(doc.author)} · {ago(doc.created_at)}
        </span>
        {doc.version > 1 && (
          <button
            type="button"
            aria-pressed={compare}
            onClick={() => setCompare((c) => !c)}
            className={clsx("ml-auto min-h-8 rounded-md px-2.5", compare ? "bg-accent-soft text-[#ffb98a]" : "text-accent hover:underline")}
          >
            {compare ? `Comparing with v${doc.version - 1}` : `Compare with v${doc.version - 1}`}
          </button>
        )}
      </div>
      {compare && previous.data ? (
        <VersionDiff before={previous.data.content} after={doc.content} />
      ) : (
      <EditableBox
        label={`Edit ${name}`}
        onEdit={() => {
          setDraft(doc.content);
          setEditing(true);
        }}
      >
        <Markdown>{doc.content}</Markdown>
      </EditableBox>
      )}
    </div>
  );
}

/** What changed between two versions of a document, line by line. */
function VersionDiff({ before, after }: { before: string; after: string }) {
  const lines = useMemo(() => lineDiff(before, after), [before, after]);

  return (
    <div role="region" aria-label="Changes between versions" className="overflow-x-auto rounded-xl border border-line bg-[#0f0e0b] py-2 font-mono text-[12.5px] leading-[1.65]">
      {lines.map((l, i) => (
        <div
          key={i}
          className={clsx(
            "px-4 whitespace-pre-wrap",
            l.kind === "add" && "bg-[#13291c] text-[#a6ecbd]",
            l.kind === "del" && "bg-[#2e1517] text-[#ffb3b3] line-through decoration-[#ffb3b3]/40",
            l.kind === "same" && "text-fg-2",
          )}
        >
          <span className="mr-3 inline-block w-3 text-subtle select-none">{l.kind === "add" ? "+" : l.kind === "del" ? "−" : ""}</span>
          {l.text || " "}
        </div>
      ))}
    </div>
  );
}

/** A note on the task: it shows in the timeline. */
function NoteForm({ taskId }: { taskId: string }) {
  const note = useAddNote(taskId);
  const [text, setText] = useState("");

  return (
    <form
      aria-label="Add a note"
      onSubmit={(e) => {
        e.preventDefault();

        if (text.trim()) note.mutate(text, { onSuccess: () => setText("") });
      }}
      className="flex flex-col gap-1.5"
    >
      {/* One line that grows as you write; Enter on its own adds a new line, the arrow sends. */}
      <div className="flex items-end gap-1.5 rounded-lg border border-line-strong bg-surface pr-1.5 focus-within:border-accent">
        <textarea
          rows={1}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
          }}
          placeholder="Add a note…"
          aria-label="Note"
          className="field-sizing-content max-h-48 min-h-10 min-w-0 flex-1 resize-none bg-transparent px-3 py-2.5 text-[14px] text-fg outline-none placeholder:text-subtle"
        />
        <button
          type="submit"
          aria-label="Add note"
          title="Add note (Ctrl+Enter)"
          disabled={!text.trim() || note.isPending}
          className="mb-1 flex size-8 shrink-0 items-center justify-center rounded-md text-accent hover:bg-surface-2 disabled:text-subtle disabled:hover:bg-transparent"
        >
          <SendHorizontal size={16} aria-hidden="true" />
        </button>
      </div>
      <ErrorText error={note.error} />
    </form>
  );
}

/** The task's labels, saved as they change; other tasks' labels are offered. */
/** A plugin's section of a task's details: its name above its frame, hidden while the frame shows nothing. */
function PluginDetails({ view, projectId, taskId }: { view: PluginView; projectId: string; taskId: string }) {
  const [shown, setShown] = useState(false);

  return (
    // Laid out while hidden (a frame out of the layout never measures what it shows): only its height is 0.
    <section aria-label={shown ? view.view.name : undefined} aria-hidden={!shown} className={clsx("flex flex-col gap-1.5", shown && "mb-5")}>
      <div hidden={!shown} className="flex items-center justify-between gap-2">
        <h2 className="text-[11px] tracking-wide text-subtle">{view.view.name.toUpperCase()}</h2>
        <PluginAbout view={view} />
      </div>
      <PluginFrame view={view} projectId={projectId} taskId={taskId} fit onHeight={(h) => setShown(h > 0)} />
    </section>
  );
}

function TaskLabels({ task, projectId }: { task: Task; projectId: string }) {
  const board = useQuery(boardQuery(projectId));
  const update = useUpdateTask();
  const suggestions = [...new Set((board.data?.tasks ?? []).flatMap((x) => x.labels))].sort();
  // Its own copy until the server has it: a second change right after the first builds on the first.
  const [labels, setLabels] = useState(task.labels);
  // The details show twice on narrow pages (column and tab): an id each.
  const id = useId();
  const saved = task.labels.join("\0");
  useEffect(() => setLabels(saved ? saved.split("\0") : []), [saved]);

  return (
    <section className="mb-5 flex flex-col gap-1.5">
      <h2 className="text-[11px] tracking-wide text-subtle">
        <label htmlFor={id}>LABELS</label>
      </h2>
      <LabelEditor
        id={id}
        value={labels}
        suggestions={suggestions}
        onChange={(next) => {
          setLabels(next);
          update.mutate({ id: task.id, labels: next });
        }}
      />
      <ErrorText error={update.error} />
    </section>
  );
}

function TaskSessions({ projectId, task, onStart }: { projectId: string; task: Task; onStart: () => void }) {
  const sessions = useQuery(sessionsQuery(projectId));
  const usage = useQuery(taskUsageQuery(task.id));
  const spent = new Map((usage.data?.by_session ?? []).map((s) => [s.session_id, s.usage]));
  const worktrees = useQuery(worktreesQuery(projectId));
  const [choosing, setChoosing] = useState(false);
  const taskId = task.id;
  const mine = (sessions.data?.sessions ?? []).filter((s) => s.task_id === taskId).sort((a, b) => a.number - b.number);
  const wt = worktrees.data?.find((w) => w.id === task.worktree_id);
  const defaultBranch = taskBranchName(task.number, task.title);

  return (
    <div className="flex flex-col gap-5">
      <section className="flex flex-col gap-1.5">
        <h2 className="flex items-center justify-between text-[11px] tracking-wide text-subtle">
          WORKTREE
          <button type="button" onClick={() => setChoosing(true)} className="text-accent">
            Change
          </button>
        </h2>
        {wt ? (
          <dl className="grid grid-cols-[64px_1fr] gap-x-3 gap-y-1.5 text-[12px]">
            <dt className="text-subtle">Folder</dt>
            <dd className="truncate font-mono text-fg-2" title={wt.path}>
              {folderName(wt)}
            </dd>
            <dt className="text-subtle">Branch</dt>
            <dd className="truncate font-mono text-fg-2">{wt.branch ?? "detached"}</dd>
            {wt.status && (
              <>
                <dt className="text-subtle">Changes</dt>
                <dd className="text-fg-2">
                  {wt.status.changed} changed · {wt.status.untracked} untracked
                  {wt.status.ahead ? ` · ↑${wt.status.ahead}` : ""}
                </dd>
              </>
            )}
          </dl>
        ) : (
          <p className="text-[12px] text-subtle">
            A new worktree on <span className="font-mono text-fg-2">{task.branch ?? defaultBranch}</span> is created when
            work starts.
          </p>
        )}
      </section>
      <TaskWorktreeDialog open={choosing} onClose={() => setChoosing(false)} task={task} defaultBranch={defaultBranch} />
      <section className="flex flex-col gap-1.5">
        <h2 className="flex items-center justify-between text-[11px] tracking-wide text-subtle">
          SESSIONS
          <button type="button" onClick={onStart} className="text-accent">
            + New
          </button>
        </h2>
        {mine.length === 0 && <p className="text-[12px] text-subtle">No sessions yet.</p>}
        {mine.map((s) => (
          <Link
            key={s.id}
            to="/p/$projectId/sessions/$sessionId"
            params={{ projectId, sessionId: s.id }}
            className={clsx(
              "flex items-center gap-2 rounded-lg border border-line px-2.5 py-2 hover:bg-surface-2",
              // Finished ones step back: what still runs (or waits for you) stands out.
              s.state === "exited" ? "opacity-70" : "bg-surface",
            )}
            style={{ marginLeft: s.parent_id && mine.some((p) => p.id === s.parent_id) ? 16 : 0 }}
          >
            <StateDot state={s.state} />
            <span className="font-mono text-[12px] text-subtle">#{s.number}</span>
            <div className="min-w-0 flex-1">
              {/* Named after the task they all work on, they looked alike: the role tells them apart. */}
              <p className="truncate">{sessionName(s, task.title)}</p>
              <p className="truncate text-[11px] text-subtle">
                {harnessAndModel({ ...s, role: s.title === task.title ? null : s.role })} ·{" "}
                {statusNote(s) ?? (s.state === "exited" ? "finished" : (s.activity ?? stateLabel[s.state]))}
              </p>
            </div>
            {spent.get(s.id) && formatCost(spent.get(s.id)!) && (
              <span className="text-[11px] text-subtle tabular-nums" title={usageDetail(spent.get(s.id)!)}>
                {formatCost(spent.get(s.id)!)}
              </span>
            )}
            {s.role === "assistant" && <span className="rounded bg-accent-soft px-1.5 py-0.5 text-[10px] text-accent">assistant</span>}
            {s.relation !== "root" && <span className="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted">{s.relation}</span>}
          </Link>
        ))}
      </section>
    </div>
  );
}

/**
 * While the task waits for you: its branch changes nothing (the agent found nothing to do), so
 * there is nothing to review or push. Says so, and offers the workflow's last column.
 */
function NothingToReview({
  projectId,
  task,
  waits,
  last,
  onMove,
}: {
  projectId: string;
  task: Task;
  waits: boolean;
  last: WorkflowState | undefined;
  onMove: (state: string) => void;
}) {
  const nothing = useNothingChanged(projectId, task.worktree_id, waits);

  if (!nothing) return null;

  return (
    <div role="note" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line bg-surface px-3 py-2.5">
      <p className="min-w-0 flex-1 text-fg-2">The branch changes nothing yet: there is nothing to review or push.</p>
      {last && last.id !== task.state && (
        <Button onClick={() => onMove(last.id)}>Move to {last.name}</Button>
      )}
    </div>
  );
}

/**
 * What waits for you first, when it is your step of the workflow: the board's card says so, and the
 * Overview started with the description. The buttons themselves stay where they are (the header,
 * on a phone the bar at the bottom).
 */
function YourStep({ task, flow, own, sessions, decides }: { task: Task; flow: Workflow | undefined; own: TaskButton[]; sessions: AgentSession[]; decides: string | null }) {
  const me = useQuery(sessionQuery).data?.user.id;
  const busy = sessions.some((s) => (s.state === "starting" || s.state === "working" || s.state === "waiting") && s.role !== "assistant");
  const labels = own.filter((b) => b.to !== task.state || b.input).map((b) => `“${b.label}”`);

  // Not in the backlog (up next) or done, not while agents work or ask, not someone else's task.
  if (!flow || labels.length === 0 || busy || task.state === flow.initial || task.state === flow.states.at(-1)?.id) return null;

  if (task.assignee_id && me && task.assignee_id !== me) return null;
  const choice = labels.length === 1 ? labels[0] : `${labels.slice(0, -1).join(", ")} or ${labels.at(-1)}`;

  return (
    <p role="status" aria-label="Your step" className="flex items-start gap-2 rounded-lg border border-[#5a3418] bg-accent-soft px-3.5 py-2.5 text-[13.5px] text-fg">
      <span className="mt-1.5 size-2 shrink-0 rounded-full bg-waiting" aria-hidden="true" />
      <span>
        <span className="font-medium">Your step.</span> {decides ? `Read ${decides.charAt(0).toLowerCase()}${decides.slice(1)} below, then choose ` : "Choose "}
        {choice}
        <span className="max-sm:hidden">, at the top.</span>
        <span className="sm:hidden">, at the bottom.</span>
      </span>
    </p>
  );
}

/**
 * The agents at work on the task right now, with what they do: the Overview said nothing while
 * the builder or a reviewer worked. Each leads to its session.
 */
function WorkingNow({ projectId, sessions }: { projectId: string; sessions: AgentSession[] }) {
  const busy = sessions.filter((s) => (s.state === "starting" || s.state === "working" || s.state === "waiting") && s.role !== "assistant" && !s.parent_id);

  if (busy.length === 0) return null;

  return (
    <ul aria-label="Working now" className="flex flex-col gap-1.5">
      {busy.map((s) => (
        <li key={s.id}>
          <Link
            to="/p/$projectId/sessions/$sessionId"
            params={{ projectId, sessionId: s.id }}
            className={clsx(
              "flex min-h-11 items-center gap-2.5 rounded-lg border px-3 py-2 hover:border-muted",
              s.state === "waiting" ? "border-[#5a3418] bg-accent-soft" : "border-line bg-surface",
            )}
          >
            <span className={clsx("size-2 shrink-0 rounded-full", s.state === "waiting" ? "bg-waiting" : "bg-working animate-pulse")} aria-hidden="true" />
            <span className="shrink-0 font-medium">
              {capitalize(s.role ?? "agent")} {s.state === "waiting" ? "needs you" : s.state === "starting" ? "is starting" : "is working"}
            </span>
            {s.activity && <span className="min-w-0 truncate font-mono text-[12px] text-muted">{s.activity}</span>}
          </Link>
        </li>
      ))}
    </ul>
  );
}


function EditTaskDialog({
  open,
  onClose,
  id,
  title,
  description,
  onDelete,
  deleteError,
}: {
  open: boolean;
  onClose: () => void;
  id: string;
  title: string;
  description: string;
  onDelete: () => void;
  deleteError: unknown;
}) {
  const update = useUpdateTask();
  const [t, setT] = useState(title);
  const [d, setD] = useState(description);
  useEffect(() => {
    if (open) {
      setT(title);
      setD(description);
    }
  }, [open, title, description]);

  return (
    <Dialog open={open} onClose={onClose} title="Edit task" wide>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          update.mutate({ id, title: t, description: d }, { onSuccess: onClose });
        }}
        className="flex flex-col gap-4"
      >
        <Field label="Title" htmlFor="edit-title">
          <Input id="edit-title" required value={t} onChange={(e) => setT(e.target.value)} />
        </Field>
        <Field label="Description (Markdown)" htmlFor="edit-description">
          <Textarea id="edit-description" rows={12} value={d} onChange={(e) => setD(e.target.value)} />
        </Field>
        <ErrorText error={update.error ?? deleteError} />
        <div className="flex gap-2">
          <Button variant="danger" onClick={onDelete} className="mr-auto">
            <Trash2 size={14} aria-hidden="true" /> Delete task
          </Button>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={update.isPending}>
            Save
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function StartSessionDialog({
  open,
  onClose,
  projectId,
  taskId,
  worktreeId,
  moveOn,
}: {
  open: boolean;
  onClose: () => void;
  projectId: string;
  taskId: string;
  worktreeId: string | null;
  /** The column the task may move on to as work starts. */
  moveOn?: WorkflowState;
}) {
  const start = useStartTaskSession(taskId);
  const move = useMoveTask();
  const [moving, setMoving] = useState(true);
  const harnesses = useHarnesses(projectId);
  const worktrees = useQuery(worktreesQuery(projectId));
  const navigate = useNavigate();
  const [harness, setHarness] = useState<HarnessId>(harnesses.first);
  const none = harnesses.data?.length === 0;
  const [model, setModel] = useState("");
  const [profile, setProfile] = useState<Profile | undefined>();
  const [mode, setMode] = useState("");
  const [agent, setAgent] = useState<{ name: string; spec?: AgentSpec }>({ name: "" });
  // "" = the task's own worktree (created if it has none yet).
  const [worktree, setWorktree] = useState("");
  const [prompt, setPrompt] = useState("");
  const files = useQuery(taskFilesQuery(taskId));
  const fileCount = files.data?.length ?? 0;
  const [sendFiles, setSendFiles] = useState(true);
  const own = worktrees.data?.find((w) => w.id === worktreeId);

  return (
    <Dialog open={open} onClose={onClose} title="Start a session for this task" wide>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          start.mutate(
            {
              harness,
              prompt: prompt || undefined,
              model: model || undefined,
              worktree_id: worktree || undefined,
              profile_id: profile?.id,
              task_files: fileCount > 0 && sendFiles,
              permission_mode: mode || undefined,
              agent: agent.name || undefined,
            },
            {
              onSuccess: (s) => {
                if (moveOn && moving) move.mutate({ id: taskId, state: moveOn.id });
                onClose();
                void navigate({ to: "/p/$projectId/sessions/$sessionId", params: { projectId, sessionId: s.id } });
              },
            },
          );
        }}
        className="flex flex-col gap-4"
      >
        {none && <NoHarness />}
        <Field label="Agent" htmlFor="ts-agent" hint={agentHint(agent.spec)}>
          <AgentPicker
            id="ts-agent"
            projectId={projectId}
            value={agent.name}
            onChange={(name, spec) => {
              setAgent({ name, spec });

              if (spec) {
                setHarness(spec.harness);
                setModel("");
                setMode("");
                setProfile(undefined);
              }
            }}
          />
        </Field>
        <div className="grid gap-4 sm:grid-cols-[11rem_1fr]">
          <Field label="Harness" htmlFor="ts-harness">
            <Select
              id="ts-harness"
              value={harness}
              disabled={!!agent.spec}
              onChange={(e) => {
                setHarness(harnessOf(e.target.value));
                setModel("");
                setMode("");
                setProfile(undefined);
              }}
            >
              {(harnesses.data ?? [{ harness: preferredHarness(), installed: true }]).map((h) => (
                <option key={h.harness} value={h.harness} disabled={!h.installed}>
                  {harnessName(h.harness)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Profile" htmlFor="ts-profile">
            <ProfilePicker id="ts-profile" harness={harness} value={profile?.id ?? ""} onChange={(_, p) => setProfile(p)} />
          </Field>
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Model" htmlFor="ts-model" hint={profileModelHint(profile, model)}>
            <ModelPicker id="ts-model" harness={harness} value={model} onChange={setModel} />
          </Field>
          <Field label="Mode" htmlFor="ts-mode">
            <ModeSelect id="ts-mode" harness={harness} chat={startsAsChat(harness, !!profile?.terminal)} value={mode} onChange={setMode} />
          </Field>
        </div>
        <Field label="Worktree" htmlFor="ts-wt" hint="Sessions normally run in the task's worktree.">
          <Select id="ts-wt" value={worktree} onChange={(e) => setWorktree(e.target.value)}>
            <option value="">{own ? `Task's worktree (${worktreeLabel(own)})` : "Task's worktree (created now)"}</option>
            {worktrees.data
              ?.filter((w) => w.id !== worktreeId)
              .map((w) => (
                <option key={w.id} value={w.id}>
                  {worktreeLabel(w)}
                </option>
              ))}
          </Select>
        </Field>
        <Field label="Prompt (optional)" htmlFor="ts-prompt" hint="The agent knows which task it works on and can read it with its Stithy tools.">
          <Textarea id="ts-prompt" rows={5} value={prompt} onChange={(e) => setPrompt(e.target.value)} />
        </Field>
        {fileCount > 0 && (
          <label className="-mt-1 flex items-center gap-2 text-fg-2">
            <input type="checkbox" checked={sendFiles} onChange={(e) => setSendFiles(e.target.checked)} className="size-4 accent-accent" />
            Send the task's {fileCount === 1 ? "attachment" : `${fileCount} attachments`} with the prompt
          </label>
        )}
        {moveOn && (
          <label className="-mt-1 flex items-center gap-2 text-fg-2">
            <input type="checkbox" checked={moving} onChange={(e) => setMoving(e.target.checked)} className="size-4 accent-accent" />
            Move the task to {moveOn.name} too
          </label>
        )}
        <NoRunnerNotice />
        <ErrorText error={start.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={start.isPending || none}>
            Start session
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function NewDocumentDialog({
  open,
  onClose,
  taskId,
  onCreated,
}: {
  open: boolean;
  onClose: () => void;
  taskId: string;
  onCreated: (name: string) => void;
}) {
  const save = useSaveDocument(taskId);
  const [name, setName] = useState("");
  const [content, setContent] = useState("");

  return (
    <Dialog open={open} onClose={onClose} title="New document" wide>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate(
            { name, content },
            {
              onSuccess: () => {
                onCreated(name);
                setName("");
                setContent("");
                onClose();
              },
            },
          );
        }}
        className="flex flex-col gap-4"
      >
        <Field label="Name" htmlFor="doc-name" hint="a-z, 0-9, _ or -. Templates use it as {{doc.<name>}}.">
          <Input id="doc-name" required value={name} onChange={(e) => setName(e.target.value.toLowerCase())} className="font-mono" placeholder="notes" />
        </Field>
        <Field label="Content (Markdown)" htmlFor="doc-content">
          <Textarea id="doc-content" rows={10} value={content} onChange={(e) => setContent(e.target.value)} />
        </Field>
        <ErrorText error={save.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={save.isPending || !name}>
            Create
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

const menuItem =
  "flex min-h-9 w-full items-center gap-2.5 rounded-md px-2.5 text-left text-[13px] outline-none hover:bg-surface-2 focus-visible:bg-surface-2 max-sm:min-h-11";

/** The task's "…" menu: edit, switch to another workflow, delete. */
function TaskMenu({
  onTerminal,
  onSandboxTerminal,
  onEdit,
  onSwitch,
  onDelete,
}: {
  /** Opens a terminal in the task's worktree. */
  onTerminal: () => void;
  /** Opens a terminal in the project's sandbox. */
  onSandboxTerminal?: () => void;
  onEdit: () => void;
  onSwitch?: () => void;
  onDelete: () => void;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus();
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);

    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  const pick = (action: () => void) => () => {
    setOpen(false);
    action();
  };

  return (
    <div ref={root} className="relative ml-auto shrink-0">
      <button
        type="button"
        aria-label="Task menu"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex size-9 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg max-sm:size-11"
      >
        <Ellipsis size={17} aria-hidden="true" />
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Task"
          className="absolute top-full right-0 z-40 mt-1 flex w-56 flex-col rounded-lg border border-line-strong bg-panel p-1 shadow-xl"
        >
          <button type="button" role="menuitem" onClick={pick(onEdit)} className={clsx(menuItem, "text-fg-2")}>
            <Pencil size={15} aria-hidden="true" /> Edit task
          </button>
          <button type="button" role="menuitem" onClick={pick(onTerminal)} className={clsx(menuItem, "text-fg-2")}>
            <SquareTerminal size={15} aria-hidden="true" /> Open a terminal
          </button>
          {onSandboxTerminal && (
            <button type="button" role="menuitem" onClick={pick(onSandboxTerminal)} className={clsx(menuItem, "text-fg-2")}>
              <ShieldCheck size={15} aria-hidden="true" /> Terminal in the sandbox
            </button>
          )}
          {onSwitch && (
            <button type="button" role="menuitem" onClick={pick(onSwitch)} className={clsx(menuItem, "text-fg-2")}>
              <ArrowRightLeft size={15} aria-hidden="true" /> Switch workflow…
            </button>
          )}
          <button type="button" role="menuitem" onClick={pick(onDelete)} className={clsx(menuItem, "text-[#ff9b9b]")}>
            <Trash2 size={15} aria-hidden="true" /> Delete task
          </button>
        </div>
      )}
    </div>
  );
}

/** Moves the task to another of the project's workflows, to its first column. */
function SwitchWorkflowDialog({
  open,
  onClose,
  task,
  workflows,
  all,
  current,
  running,
}: {
  open: boolean;
  onClose: () => void;
  task: Task;
  workflows: ProjectWorkflow[];
  /** All of the project's workflows, which give each its colour. */
  all: ProjectWorkflow[];
  /** The workflow it follows now. */
  current?: string;
  running: number;
}) {
  const switchTo = useSwitchWorkflow();
  const [picked, setPicked] = useState<string | null>(null);
  // Picked: with several to choose from none is chosen for you (the one other workflow, only, is).
  const target = workflows.find((w) => w.id === picked) ?? (workflows.length === 1 ? workflows[0] : undefined);
  const first = target?.workflow.states.find((s) => s.id === target.workflow.initial)?.name;

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!target) return;
    switchTo.mutate({ taskId: task.id, workflowId: target.id }, { onSuccess: onClose });
  };

  return (
    <Dialog open={open} onClose={onClose} title={`Switch #${task.number} to another workflow`}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {current && (
          <p className="text-[13px] text-muted">
            It follows <b className="font-medium text-fg">{current}</b> now. Switch it to:
          </p>
        )}
        <div role="radiogroup" aria-label="Workflow" className="flex flex-col gap-2">
          {workflows.map((w) => (
            <button
              key={w.id}
              type="button"
              role="radio"
              aria-checked={w.id === target?.id}
              onClick={() => setPicked(w.id)}
              className={clsx(
                "flex min-h-11 flex-col gap-0.5 rounded-lg border px-3 py-2 text-left",
                w.id === target?.id ? "border-accent bg-accent-soft" : "border-line-strong hover:border-muted",
              )}
            >
              <span className="flex items-center gap-2 font-medium text-fg">
                <WorkflowMark color={workflowColor({ workflows: all }, w.id)} />
                {w.workflow.name}
                {w.is_default && <span className="ml-1.5 text-[12px] font-normal text-subtle"><span className="sr-only">, the </span>default</span>}
              </span>
              <span className="truncate text-[12px] text-muted">{w.workflow.states.map((s) => s.name).join(" → ")}</span>
            </button>
          ))}
        </div>
        <p className="text-[13px] text-muted">
          It goes to {first ? `“${first}”, its` : "the workflow's"} first column, and nothing runs on the way.
          {" "}
          {running > 0
            ? `Its ${running === 1 ? "agent keeps" : `${running} agents keep`} running, and its worktree stays.`
            : "Its worktree, documents and timeline stay."}
        </p>
        <ErrorText error={switchTo.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!target || switchTo.isPending}>
            Switch
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
