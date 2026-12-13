import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { getRouteApi, useBlocker, useNavigate } from "@tanstack/react-router";
import { AlertTriangle, Blocks, Braces, Ellipsis, Library as LibraryIcon, Plus, Star, Trash2, X, Workflow as GraphIcon } from "lucide-react";
import clsx from "clsx";
import { useScrollFade } from "../scrollFade";

import type { BlockIssue, ProjectWorkflow, Workflow } from "../api";
import { defaultWorkflow, tasksOf } from "../workflows";
import { BackButton } from "../components/BackButton";
import { Dialog } from "../components/Dialog";
import { SaveToLibraryButton, SaveToLibraryDialog } from "../components/Library";
import { PluginFrame } from "../components/PluginFrame";
import { usePluginBadge } from "../components/PluginBadge";
import { viewIcon } from "../components/useApps";
import { usePluginViews, viewKey } from "../views";
import type { PluginView } from "../api";
import { WorkflowProposalCard } from "../components/WorkflowProposalCard";
import { WorkflowCanvas, type Selection } from "../components/WorkflowCanvas";
import { WorkflowInspector } from "../components/WorkflowInspector";
import { AddBlockDialog, BlockIssues, NewWorkflowDialog, openIssues } from "../components/WorkflowBlocks";
import { Button, ErrorText, Field, Input, PageHeader, Select, Textarea } from "../components/ui";
import { ask } from "../components/Confirm";
import { useMultiUser } from "../system";
import { TeamUpdates } from "../team/TeamLibrary";
import {
  assistantQuery,
  boardQuery,
  projectsQuery,
  useDeleteWorkflow,
  useSaveWorkflow,
  useSetDefaultWorkflow,
} from "../queries";
import { addState, autoLayout, canonical, edgeProblems, problemsOf, withoutPositions } from "../workflowEdit";
import { fields, list } from "../parse";
import { LayoutTools, UndoRedo, useArrange } from "../components/flow/FlowTools";
import { changedNode, useHistory, useUndoKeys } from "../history";
import { WorkflowMark, workflowColor } from "../components/WorkflowTag";

const route = getRouteApi("/app/p/$projectId/workflow");

/** The project's workflows: one is edited at a time, picked in the switcher above. */
export function WorkflowPage() {
  const { projectId } = route.useParams();
  const search = route.useSearch();
  const board = useQuery(boardQuery(projectId));
  const workflows = board.data?.workflows ?? [];
  const current = workflows.find((w) => w.id === search.workflow) ?? (board.data ? defaultWorkflow(board.data) : undefined);

  if (board.error) return <ErrorText error={board.error} />;

  if (!current) return <div className="p-6 text-subtle">Loading…</div>;

  // A fresh editor per workflow, so a draft never carries over to another one.
  return <WorkflowEditor key={current.id} projectId={projectId} current={current} workflows={workflows} />;
}

/** Edits one of the project's workflows as a draft; nothing changes until it's saved. */
function WorkflowEditor({
  projectId,
  current,
  workflows,
}: {
  projectId: string;
  current: ProjectWorkflow;
  workflows: ProjectWorkflow[];
}) {
  const navigate = useNavigate();

  const toBoard = useCallback(
    () => void navigate({ to: "/p/$projectId/board", params: { projectId }, search: { workflow: current.id } }),
    [navigate, projectId, current.id],
  );

  const board = useQuery(boardQuery(projectId));
  // Owners and admins change the workflows; members look at them.
  const manage = useQuery(projectsQuery).data?.find((p) => p.id === projectId)?.can_manage ?? false;
  const save = useSaveWorkflow(projectId, current.id);
  const saved = current.workflow;
  const [creating, setCreating] = useState(false);
  // A short "Saved" after saving, as the unsaved bar goes away.
  const [justSaved, setJustSaved] = useState(false);
  useEffect(() => {
    if (!justSaved) return;
    const t = setTimeout(() => setJustSaved(false), 2500);

    return () => clearTimeout(t);
  }, [justSaved]);
  const [deleting, setDeleting] = useState(false);
  const setDefault = useSetDefaultWorkflow(projectId);
  const open = (id: string) => void navigate({ to: "/p/$projectId/workflow", params: { projectId }, search: { workflow: id } });
  // Every change can be undone, also after saving (it's then unsaved again).
  const history = useHistory<Workflow | null>(() => null);
  const { value: draft, set: setDraft } = history;
  const [selection, setSelection] = useState<Selection>(null);
  const [json, setJson] = useState(false);
  // Save to library, opened from "…" on a phone.
  const [libraryOpen, setLibraryOpen] = useState(false);
  const search = route.useSearch();
  // Plugins' panels beside the canvas (Workflow health's), one open at a time.
  const panels = usePluginViews(projectId, "workflow");
  const [panelKey, setPanelKey] = useState<string | null>(search.panel ?? null);
  const panel = panels.find((v) => viewKey(v) === panelKey);
  const assistant = useQuery(assistantQuery(projectId));
  const [auto, setAuto] = useArrange("stithy.workflow.auto");
  const [columns, setColumns] = useState(4);
  const [adding, setAdding] = useState(false);

  /** What the last added block couldn't wire, against the draft it made. */
  const [added, setAdded] = useState<{
    block: string;
    issues: BlockIssue[];
    base: Workflow;
    action?: "adding" | "updating";
    /** The draft before it was added: undone back to it, the block's issues go (and come back on redo). */
    before?: Workflow;
  } | null>(null);

  /** The assistant was asked to fix it: its applied proposal replaces the draft. */
  const fixing = useRef(false);
  /** The saved version the draft started from, to tell whether it was edited. */
  const lastSaved = useRef<Workflow | null>(null);
  // With automatic placement, positions are the layout's business.
  const comparable = (wf: Workflow) => canonical(auto ? withoutPositions(wf) : wf);
  // The saved version as it was shown when placing by hand began: its places are no change.
  const [laidOut, setLaidOut] = useState<Workflow | null>(null);
  const dirty = !!draft && !!saved && comparable(draft) !== comparable(!auto && laidOut ? laidOut : saved);

  useBlocker({
    shouldBlockFn: async () => manage && dirty && !(await ask({ title: "Leave without saving your changes to the workflow?", confirm: "Leave", danger: true })),
    enableBeforeUnload: () => manage && dirty,
  });

  // Undo and redo select what they brought back or changed, so it shows.
  const step = (back: boolean) => {
    const to = back ? history.stacks.past.at(-1) : history.stacks.future[0];
    const id = to && draft ? changedNode(draft, to) : undefined;

    if (back) history.undo();
    else history.redo();

    if (id) setSelection({ kind: "node", id });
  };

  const undoRedo = { undo: () => step(true), redo: () => step(false) };
  useUndoKeys(undoRedo, manage);

  const toggleAuto = (on: boolean) => {
    setAuto(on);

    // Placing by hand starts from what was shown (saved places may predate the stages' bands, which then
    // couldn't be drawn); unchanged, that is no change to save.
    if (on || !draft) {
      setLaidOut(null);

      return;
    }

    const laid = autoLayout(draft, columns);
    history.replace(laid);
    setLaidOut(dirty ? null : laid);
  };

  // Follow the saved workflow until the user starts editing.
  useEffect(() => {
    if (saved && fixing.current) {
      fixing.current = false;
      lastSaved.current = saved;
      setAdded(null);
      setDraft(saved);

      return;
    }

    // An unedited draft (still the version saved before) follows the new one, e.g. an applied proposal;
    // comparing with the new version would call the old one unsaved changes, and saving it undo the change.
    const before = lastSaved.current;
    lastSaved.current = saved;
    setLaidOut(null);

    // A new start for undo, too: the version loaded is another one.
    if (saved && (!draft || (before && comparable(draft) === comparable(before)))) history.reset(saved);
    // Only a new saved version should reset the draft.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [saved]);

  // Opened with the assistant's proposal: it comes into the draft, unsaved (undo brings back what was there).
  const proposal = assistant.data?.proposal;
  const proposed = proposal && !proposal.new && (proposal.workflow_id ? proposal.workflow_id === current.id : current.is_default) ? proposal : undefined;
  const loadedProposal = useRef<number | null>(null);
  useEffect(() => {
    if (!search.proposal || !proposed || !saved || loadedProposal.current === proposed.created_at) return;
    loadedProposal.current = proposed.created_at;
    setDraft(proposed.workflow);
    setSelection(null);
    setAdded(null);
  }, [search.proposal, proposed, saved, setDraft]);
  const inEditor = !!proposed && loadedProposal.current === proposed.created_at;

  const found = draft ? problemsOf(draft) : [];
  const problems = found.map((p) => p.text);

  // What undo took away isn't selected any more.
  const shownSelection: Selection =
    draft && selection && (selection.kind === "node" ? draft.nodes.some((n) => n.id === selection.id) : selection.kind === "lane" ? draft.states.some((st) => st.id === selection.id) : draft.edges.some((e) => e.from === selection.from && e.to === selection.to))
      ? selection
      : null;

  const removedWithTasks = (() => {
    if (!draft || !board.data) return [];
    const kept = new Set(draft.states.map((s) => s.id));
    const mine = tasksOf(board.data, current.id);

    return (saved?.states ?? []).filter((s) => !kept.has(s.id) && mine.some((t) => t.state === s.id));
  })();

  const submit = async () => {
    if (!draft) return;

    if (removedWithTasks.length) {
      const start = draft.states.find((s) => s.id === draft.initial)?.name ?? "the start state";
      const names = removedWithTasks.map((s) => `“${s.name}”`).join(", ");

      if (!(await ask({ title: "Save the workflow?", text: `Tasks in ${names} move to “${start}”.`, confirm: "Save" }))) return;
    }

    // Stored positions also order chains that run on the same trigger.
    save.mutate(auto ? autoLayout(draft, columns) : draft, { onSuccess: () => setJustSaved(true) });
  };

  const replace = (wf: Workflow) => {
    setDraft(wf);
    setSelection(null);
    setAdded(null);
  };

  // The block taken out again: nothing of it is left to check.
  const blockGone = (wf: Workflow, base: Workflow, name: string) =>
    (base.origins ?? []).some((o) => o.kind === "block" && o.name === name) &&
    !(wf.origins ?? []).some((o) => o.kind === "block" && o.name === name);

  const undone = !!added?.before && !!draft && canonical(draft) === canonical(added.before);
  const issues = added && draft && !undone && !blockGone(draft, added.base, added.block) ? openIssues(added.issues, added.base, draft) : [];
  // The team's library: what others shared, and updates of what came from it.
  const library = useMultiUser();

  const editorApi = draft && {
    projectId,
    draft,
    dirty,
    setDraft,
    replace,
    showIssues: (block: string, found: BlockIssue[], base: Workflow, action?: "adding" | "updating") => {
      setSelection(null);
      setAdded(found.length ? { block, issues: found, base, action } : null);
    },
  };

  /** Adds a column, ready to be named: its settings open. */
  const newColumn = () => {
    if (!draft) return;
    // Before the last column when it's where work ends ("Done": nothing there moves a task on); else after it.
    const last = draft.states.at(-1);
    const ends = !!last && draft.states.length > 1 && !draft.nodes.some((n) => n.state === last.id && n.type === "move_to" && n.to !== last.id);
    const at = ends ? draft.states.length - 1 : draft.states.length;
    const next = addState(draft, "New column", at);
    const id = next.states[at]!.id;
    setDraft(next);

    setSelection({ kind: "lane", id });
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* The workflow's name is in the field below (and in its tab when there are several), not here too. */}
      <PageHeader leading={<BackButton up={toBoard} />} title="Workflow">
        {manage && (
          <Button onClick={() => setCreating(true)} className="shrink-0 !min-h-8 max-sm:!min-h-10" aria-label="New workflow" title="Add another workflow">
            <Plus size={14} aria-hidden="true" /> <span className="max-sm:hidden">New workflow</span>
          </Button>
        )}
      </PageHeader>
      {workflows.length > 1 && <WorkflowSwitcher current={current} workflows={workflows} onOpen={open} />}
      {proposal && (
        <div className="flex max-h-[40vh] flex-col gap-2 overflow-y-auto border-b border-line px-4 py-3 sm:px-5">
          {inEditor ? (
            <p role="note" className="text-[12.5px] text-fg-2">
              The proposal is in the editor below: change what you like there. Apply saves it as the workflow; Discard drops it.
            </p>
          ) : (
            proposed &&
            manage && (
              <Button className="self-start" onClick={() => void navigate({ to: "/p/$projectId/workflow", params: { projectId }, search: { workflow: current.id, proposal: true }, replace: true, ignoreBlocker: true })}>
                <GraphIcon size={14} aria-hidden="true" /> Show it in the editor
              </Button>
            )
          )}
          <WorkflowProposalCard
            key={proposal.created_at}
            projectId={projectId}
            proposal={proposal}
            canApply={assistant.data?.can_manage ?? false}
            collapsible={inEditor}
            edited={inEditor && draft ? draft : undefined}
          />
        </div>
      )}

      {draft && (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-2 border-b border-line px-4 py-2 sm:px-5">
          {manage ? (
            <>
          {/* On a phone the name and the assistant are in "…": one row of tools is left above the columns. */}
          <label className="flex min-w-0 flex-1 items-center gap-2 sm:flex-none max-sm:hidden">
            <span className="text-subtle">Name</span>
            <Input
              value={draft.name}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              className="!h-8 min-w-0 sm:w-56 max-sm:!h-10"
            />
          </label>
          {/* On a phone the buttons wrap: a strip scrolled sideways hid the last ones. */}
          <div className="flex items-center gap-2 sm:ml-auto max-sm:flex-1 max-sm:flex-wrap">
            {/* On a phone short words ("Column", "Block"): a bare "+" was taken for New workflow's. Save to library is in "…". */}
            <Button onClick={newColumn} aria-label="Add column" title="Add column" className="shrink-0 !min-h-8 max-sm:!min-h-10 max-sm:!px-2.5">
              <Plus size={14} aria-hidden="true" /> <span className="max-sm:hidden">Add column</span>
              <span className="sm:hidden">Column</span>
            </Button>
            <Button onClick={() => setAdding(true)} aria-label="Add block" title="Add block" className="shrink-0 !min-h-8 max-sm:!min-h-10 max-sm:!px-2.5">
              <Blocks size={14} aria-hidden="true" /> <span className="max-sm:hidden">Add block</span>
              <span className="sm:hidden">Block</span>
            </Button>
            {editorApi && <SaveToLibraryButton ed={editorApi} className="max-sm:hidden" />}
            <UndoRedo canUndo={history.canUndo} canRedo={history.canRedo} onUndo={undoRedo.undo} onRedo={undoRedo.redo} />
            {/* A phone always lays it out: one node a row. */}
            <div className="contents max-sm:hidden">
              <LayoutTools
                auto={auto}
                hint="Each chain gets a row, each branch one below it."
                onAuto={toggleAuto}
                onTidy={() => setDraft(autoLayout(draft, columns))}
              />
            </div>
          </div>
            </>
          ) : (
            <p className="mr-auto text-[12.5px] text-muted">Only the project's owners and admins change its workflows.</p>
          )}
          {panels.map((v) => (
            <PanelButton key={viewKey(v)} view={v} projectId={projectId} workflowId={current.id} open={panelKey === viewKey(v)} onToggle={() => setPanelKey((k) => (k === viewKey(v) ? null : viewKey(v)))} />
          ))}
          <MoreMenu>
            {(close) => (
              <>
                {manage && (
                  <div className="flex flex-col gap-3 border-b border-line px-2.5 pb-3 sm:hidden">
                    <Field label="Name" htmlFor="wf-name-menu">
                      <Input id="wf-name-menu" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
                    </Field>
                  </div>
                )}
                <div className="flex flex-col">
                  {/* On a phone the plugins' panels are here: the tools stay one row. */}
                  {panels.map((v) => {
                    const Icon = viewIcon(v.view.icon);

                    return (
                      <MenuButton
                        key={viewKey(v)}
                        className={clsx(menuItem, "sm:hidden")}
                        onClick={() => {
                          close();
                          setPanelKey(viewKey(v));
                        }}
                      >
                        <Icon size={15} aria-hidden="true" /> {v.view.name}
                      </MenuButton>
                    );
                  })}
                  {manage && (
                    <div className="flex flex-col sm:hidden">
                      {editorApi && (
                        <MenuButton
                          onClick={() => {
                            close();
                            setLibraryOpen(true);
                          }}
                        >
                          <LibraryIcon size={15} aria-hidden="true" /> Save to library
                        </MenuButton>
                      )}
                    </div>
                  )}
                  {manage && (
                    <MenuButton
                      onClick={() => {
                        close();
                        setJson(true);
                      }}
                    >
                      <Braces size={15} aria-hidden="true" /> Edit as JSON
                    </MenuButton>
                  )}
                  {manage && workflows.length > 1 && (
                    <>
                      <MenuButton
                        disabled={current.is_default || setDefault.isPending}
                        onClick={() => setDefault.mutate(current.id, { onSuccess: close })}
                        className={clsx(menuItem, "disabled:opacity-50 disabled:hover:bg-transparent")}
                        title="New tasks and imports without a matching rule go to the default workflow"
                      >
                        <Star size={15} aria-hidden="true" /> {current.is_default ? "The default workflow" : "Make the default"}
                      </MenuButton>
                      <MenuButton
                        disabled={current.is_default}
                        onClick={() => {
                          close();
                          setDeleting(true);
                        }}
                        className={clsx(menuItem, "!text-danger disabled:opacity-50 disabled:hover:bg-transparent")}
                        title={current.is_default ? "Make another workflow the default first" : undefined}
                      >
                        <Trash2 size={15} aria-hidden="true" /> Delete workflow…
                      </MenuButton>
                      <ErrorText error={setDefault.error} />
                    </>
                  )}
                </div>
                <label className="flex items-start gap-2.5 border-t border-line px-2.5 pt-3 text-fg-2">
                  <input
                    type="checkbox"
                    checked={draft.free_moves}
                    disabled={!manage}
                    onChange={(e) => setDraft({ ...draft, free_moves: e.target.checked })}
                    className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]"
                  />
                  <span>
                    Tasks can be moved to any column by hand
                    <span className="block text-[12px] text-subtle">
                      {/* Off in a workflow without a button: its tasks couldn't move at all. */}
                      {!draft.free_moves && !draft.nodes.some((n) => n.type === "button")
                        ? "This workflow has no buttons: with this off, its tasks can't leave their column."
                        : "Without it, tasks only move through buttons and moves. Changes here are saved with the workflow."}
                    </span>
                  </span>
                </label>
              </>
            )}
          </MoreMenu>
        </div>
      )}

      {manage && editorApi && library && <TeamUpdates {...editorApi} />}
      <p role="status" className="sr-only">
        {justSaved ? `${saved.name} saved` : ""}
      </p>
      {justSaved && (
        <p
          aria-hidden="true"
          className="pointer-events-none fixed bottom-6 left-1/2 z-40 -translate-x-1/2 rounded-full border border-line-strong bg-panel px-4 py-2 text-[13px] text-done shadow-xl"
        >
          Saved {saved.name}
        </p>
      )}

      {draft && added && !undone && (
        <BlockIssues
          projectId={projectId}
          block={added.block}
          action={added.action}
          issues={issues}
          draft={draft}
          onSelect={(i) => {
            setSelection(i.node ? { kind: "node", id: i.node } : { kind: "lane", id: i.state });
          }}
          onDismiss={() => setAdded(null)}
          onAskAssistant={() => (fixing.current = true)}
        />
      )}

      <div className="relative flex min-h-0 flex-1">
      {/* Read-only for members: they look at it, the owners change it. */}
      <fieldset disabled={!manage} className="contents">
      {/* On a phone the settings go below the canvas, not over the page: the Save bar stays in reach. */}
      <div className="relative flex min-h-0 flex-1 max-sm:flex-col">
        <div className="relative min-h-0 min-w-0 flex-1">
          {draft && (
            <WorkflowCanvas
              issues={issues}
              value={draft}
              onChange={setDraft}
              selection={shownSelection}
              onSelect={setSelection}
              auto={auto}
              columns={columns}
              onColumns={setColumns}
            />
          )}
        </div>
        {draft && shownSelection && (
          <aside
            data-sheet
            aria-label="Settings"
            className="flex min-h-0 flex-col border-line bg-panel max-sm:max-h-[58%] max-sm:shrink-0 max-sm:rounded-t-2xl max-sm:border-t max-sm:shadow-2xl sm:w-[340px] sm:border-l"
          >
            <WorkflowInspector wf={draft} selection={shownSelection} onChange={setDraft} onSelect={setSelection} />
          </aside>
        )}
      </div>
      </fieldset>
      {/* A plugin's panel: beside the canvas, on a phone over the whole page. */}
      {panel && (
        <aside
          aria-label={panel.view.name}
          className="flex min-h-0 flex-col border-line bg-panel max-sm:fixed max-sm:inset-0 max-sm:z-50 sm:w-[400px] sm:border-l"
        >
          <div className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-3 max-sm:h-14">
            <b className="flex-1 truncate font-semibold">{panel.view.name}</b>
            <span className="truncate text-[12px] text-subtle" title={`From the plugin ${panel.plugin_name}`}>
              {panel.plugin_name}
            </span>
            <button type="button" aria-label={`Close ${panel.view.name}`} onClick={() => setPanelKey(null)} className="flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg max-sm:size-10">
              <X size={16} aria-hidden="true" />
            </button>
          </div>
          <PluginFrame key={`${viewKey(panel)}:${current.id}`} view={panel} projectId={projectId} at={current.id} className="min-h-0 flex-1" />
        </aside>
      )}
      </div>

      {manage && (dirty || save.error) && draft && (
        <div className="z-10 border-t border-line bg-panel/95 backdrop-blur">
          <div className="flex flex-col gap-2 px-4 py-3 sm:px-5">
            <ErrorText error={save.error} />
            {problems.length > 0 && (
              <ul aria-label="Problems" className="flex max-h-28 flex-col gap-1 overflow-auto text-[12.5px] text-waiting">
                {found.map((p) => (
                  <li key={p.text} className="flex items-start gap-1.5">
                    <AlertTriangle size={13} className="mt-0.5 shrink-0" aria-hidden="true" />
                    {/* About a node: it opens on the canvas. */}
                    {p.node ? (
                      <button type="button" onClick={() => p.node && setSelection({ kind: "node", id: p.node })} className="text-left hover:underline">
                        {p.text}
                      </button>
                    ) : (
                      p.text
                    )}
                  </li>
                ))}
              </ul>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <p data-unsaved className="mr-auto text-[12.5px] text-muted">Unsaved changes</p>
              <Button
                onClick={() => {
                  save.reset();
                  replace(saved!);
                }}
              >
                Discard
              </Button>
              <Button variant="primary" disabled={problems.length > 0 || save.isPending} onClick={submit}>
                Save
              </Button>
            </div>
          </div>
        </div>
      )}

      <NewWorkflowDialog
        projectId={projectId}
        open={creating}
        onClose={() => setCreating(false)}
        current={current}
        workflows={workflows}
        onAdded={open}
      />
      {board.data && (
        <DeleteWorkflowDialog
          projectId={projectId}
          open={deleting}
          onClose={() => setDeleting(false)}
          current={current}
          workflows={workflows}
          tasks={tasksOf(board.data, current.id).length}
          onDeleted={open}
        />
      )}
      {editorApi && <SaveToLibraryDialog open={libraryOpen} onClose={() => setLibraryOpen(false)} ed={editorApi} />}
      {draft && <JsonDialog open={json} value={draft} onClose={() => setJson(false)} onApply={replace} />}
      {draft && (
        <AddBlockDialog
          open={adding}
          onClose={() => setAdding(false)}
          draft={draft}
          onAdded={(wf, found, name) => {
            setDraft(wf);
            setSelection(null);
            setAdded(found.length ? { block: name, issues: found, base: wf, before: draft } : null);
          }}
        />
      )}
    </div>
  );
}

const menuItem = "flex min-h-9 w-full items-center gap-2 rounded-md px-2.5 text-left text-fg-2 hover:bg-surface-2 max-sm:min-h-11";

function MenuButton({ children, className, ...rest }: React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className={className ?? menuItem} {...rest}>
      {children}
    </button>
  );
}

/** A plugin's panel in the bar (Workflow health's Health), with its badge: opens it beside the canvas. */
function PanelButton({ view, projectId, workflowId, open, onToggle }: { view: PluginView; projectId: string; workflowId: string; open: boolean; onToggle: () => void }) {
  const count = usePluginBadge(view, projectId, undefined, workflowId);
  const Icon = viewIcon(view.view.icon);

  return (
    // On a phone it is in "…"; below a wide screen its icon and count alone, so the tools stay one row.
    <Button onClick={onToggle} aria-pressed={open} title={`${view.view.name}, from ${view.plugin_name}`} className="shrink-0 !min-h-8 aria-pressed:!border-accent max-xl:!px-2.5 max-sm:!hidden">
      <Icon size={14} aria-hidden="true" /> <span className="max-xl:sr-only">{view.view.name}</span>
      {count > 0 && <span className="rounded-full bg-waiting/20 px-1.5 font-mono text-[11px] leading-[18px] text-waiting">{count}</span>}
    </Button>
  );
}

/** What is used less often: the JSON, its settings, default and deleting it. */
function MoreMenu({ children }: { children: (close: () => void) => React.ReactNode }) {
  const [open, setOpen] = useState(false);
  // Opens rightwards when there's no room on the left (a phone's narrow header).
  const [rightwards, setRightwards] = useState(false);
  // It scrolls within what's left of the screen: on a phone its last items went under the tab bar.
  const [room, setRoom] = useState<number | undefined>(undefined);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    document.addEventListener("pointerdown", away);

    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  return (
    <div ref={root} className="relative shrink-0" onKeyDown={(e) => e.key === "Escape" && setOpen(false)}>
      <button
        type="button"
        aria-label="More options"
        title="JSON and settings"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => {
          const at = root.current?.getBoundingClientRect();
          setRightwards((at?.right ?? Infinity) < 18 * 16 + 8);
          // Below it, less the phone's tab bar (and a margin).
          setRoom(at ? Math.max(200, window.innerHeight - at.bottom - (window.innerWidth < 640 ? 96 : 16)) : undefined);
          setOpen((v) => !v);
        }}
        className="flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg aria-expanded:bg-surface-2 aria-expanded:text-fg max-sm:size-10"
      >
        <Ellipsis size={16} aria-hidden="true" />
      </button>
      {open && (
        <div
          // Views to switch to and settings to tick: a small dialog rather than a menu.
          role="dialog"
          aria-label="More options"
          style={{ maxHeight: room }}
          className={clsx(
            "absolute top-full z-50 mt-1 flex w-72 max-w-[calc(100vw-2rem)] flex-col gap-3 overflow-y-auto rounded-lg border border-line-strong bg-panel p-1.5 pb-3 shadow-xl",
            rightwards ? "left-0" : "right-0",
          )}
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

/** The draft as JSON, for copying or bulk edits. */
function JsonDialog({
  open,
  value,
  onClose,
  onApply,
}: {
  open: boolean;
  value: Workflow;
  onClose: () => void;
  onApply: (wf: Workflow) => void;
}) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const current = JSON.stringify(value, null, 2);
  useEffect(() => {
    if (open) {
      setText(current);
      setError(null);
    }
  }, [open, current]);

  return (
    <Dialog open={open} onClose={onClose} title="Workflow as JSON" wide>
      <div className="flex flex-col gap-3">
        <Textarea
          rows={22}
          value={text}
          onChange={(e) => setText(e.target.value)}
          spellCheck={false}
          aria-label="Workflow definition"
          className="font-mono text-[12px] leading-relaxed"
        />
        {error && <p className="rounded-lg bg-[#2a1416] px-3 py-2 text-[#f2a7a7]">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={text === current}
            onClick={() => {
              try {
                const raw = fields(JSON.parse(text));

                if (!raw || !list(raw.states)) throw new Error("it has no states");
                // SAFETY: an object with states, as exported from this page; the server checks the rest when it's saved.
                const parsed = raw as Workflow;
                const wf = { ...parsed, nodes: parsed.nodes ?? [], edges: parsed.edges ?? [] };
                // Wrong connections would just vanish from the canvas: say which, before.
                const states = new Set(wf.states.map((s) => s.id));
                // So would a move to a state it hasn't: named, with the states it has.
                const nowhere = wf.nodes.flatMap((n) => (n.type === "move_to" && !states.has(n.to) ? [`“${n.label ?? n.id}” moves to “${n.to}”, which isn't one of its states (${[...states].join(", ")}).`] : []));
                const wrong = [...edgeProblems(wf), ...nowhere];

                if (wrong.length) throw new Error(wrong.join(" "));
                onApply(wf);
                onClose();
              } catch (e) {
                setError(`Not a workflow: ${e instanceof Error ? e.message : String(e)}`);
              }
            }}
          >
            Apply to the editor
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

/** The project's workflows as tabs, when there are several. */
function WorkflowSwitcher({
  current,
  workflows,
  onOpen,
}: {
  current: ProjectWorkflow;
  workflows: ProjectWorkflow[];
  onOpen: (id: string) => void;
}) {
  // The edited tab scrolls into view, and faded edges say more are beside it (phones fit only a few).
  const list = useScrollFade<HTMLDivElement>(current.id);

  return (
    <div className="flex items-center gap-2 border-b border-line px-4 py-1.5 sm:px-5">
      <div ref={list.ref} onScroll={list.onScroll} role="tablist" aria-label="Workflows" className={clsx("flex min-w-0 flex-1 gap-1 overflow-x-auto [scrollbar-width:none]", list.fade)}>
        {workflows.map((w) => (
          <button
            key={w.id}
            type="button"
            role="tab"
            aria-selected={w.id === current.id}
            onClick={() => w.id !== current.id && onOpen(w.id)}
            className={clsx(
              "flex min-h-8 shrink-0 items-center gap-1.5 rounded-md px-2.5 whitespace-nowrap max-sm:min-h-10",
              w.id === current.id ? "bg-surface-2 text-fg" : "text-muted hover:bg-surface-2 hover:text-fg",
            )}
            title={w.workflow.name}
          >
            <WorkflowMark color={workflowColor({ workflows }, w.id)} />
            {/* Long names are cut on phones, so the next tab stays in sight. */}
            <span className="truncate max-sm:max-w-[45vw]">{w.workflow.name}</span>
            {w.is_default && (
              <span
                title="The default workflow"
                className="shrink-0 rounded bg-accent-soft px-1 font-mono text-[10px] leading-4 tracking-wide text-accent uppercase"
              >
                <span className="max-sm:hidden">default</span>
                <Star size={10} className="inline sm:hidden" aria-label="default" />
              </span>
            )}
          </button>
        ))}
      </div>
    </div>
  );
}

/** Deletes the shown workflow; its tasks switch to another one first. */
function DeleteWorkflowDialog({
  projectId,
  open,
  onClose,
  current,
  workflows,
  tasks,
  onDeleted,
}: {
  projectId: string;
  open: boolean;
  onClose: () => void;
  current: ProjectWorkflow;
  workflows: ProjectWorkflow[];
  tasks: number;
  onDeleted: (id: string) => void;
}) {
  const remove = useDeleteWorkflow(projectId);
  const others = workflows.filter((w) => w.id !== current.id);
  const [moveTo, setMoveTo] = useState("");
  const target = others.find((w) => w.id === moveTo) ?? others.find((w) => w.is_default) ?? others[0];

  const submit = (e: React.FormEvent) => {
    e.preventDefault();

    if (!target) return;
    remove.mutate(
      { workflowId: current.id, moveTo: target.id },
      {
        onSuccess: () => {
          onClose();
          onDeleted(target.id);
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title={`Delete ${current.workflow.name}?`}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {tasks > 0 ? (
          <label className="flex flex-col gap-1.5">
            <span className="text-fg-2">
              Its {tasks === 1 ? "task switches" : `${tasks} tasks switch`} to
            </span>
            <Select aria-label="Move its tasks to" value={target?.id ?? ""} onChange={(e) => setMoveTo(e.target.value)}>
              {others.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.workflow.name}
                  {w.is_default ? " (default)" : ""}
                </option>
              ))}
            </Select>
            <span className="text-[12px] text-subtle">They start in its first column; nothing runs on the way.</span>
          </label>
        ) : (
          <p className="text-muted">No tasks are in it.</p>
        )}
        <p className="text-[12.5px] text-muted">Import rules that point to it go to the default workflow.</p>
        <ErrorText error={remove.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="danger" disabled={!target || remove.isPending}>
            Delete workflow
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
