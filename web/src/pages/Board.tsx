import { useCallback, useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useNavigate, useSearch } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronDown, Pencil, Plus, Search, Store, Workflow as WorkflowIcon } from "lucide-react";

import { AssistantButton } from "../components/AssistantButton";
import { isAssistant } from "../agents";
import type { Task } from "../api";
import { ANYONE, UNASSIGNED, assignedTo, personFilterName, personFilterOptions, usePeople } from "../components/Assignee";
import { sessionQuery } from "../auth";
import { NewTaskDialog } from "../components/NewTaskDialog";
import { WorkflowProposalCard } from "../components/WorkflowProposalCard";
import { Dropdown } from "../components/Dropdown";
import { WorkflowMark, workflowColor } from "../components/WorkflowTag";
import { ErrorText, PageHeader } from "../components/ui";
import { assistantQuery, boardQuery, pluginViewsQuery, sessionsQuery } from "../queries";
import { defaultWorkflow, taskWorkflowOf } from "../workflows";
import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { BOARD_HOME, useBoardViews, viewKey, type ViewEntry } from "../views";

const route = getRouteApi("/app/p/$projectId");

/** A board view by its key (`whose-turn/turn`, `lanes/lanes`). */
type View = string;

const viewStore = "stithy.board.view";

/** The board's view, the same in every project (where the project has it): Whose turn when none was picked. */
function useView(): [View, (view: View) => void] {
  const [view, setView] = useState<View>(() => localStorage.getItem(viewStore) ?? BOARD_HOME);

  return [
    view,
    (next) => {
      localStorage.setItem(viewStore, next);
      setView(next);
    },
  ];
}

/** Stithy's own, which say nothing of being plugins (their marketplace page does). */
const own = (v: ViewEntry) => v.plugin.official;

function ViewSwitch({ view, views, onChange }: { view: View; views: ViewEntry[]; onChange: (view: View) => void }) {
  const options = views.map((v) => ({ id: v.key, label: v.name, plugin: !own(v) }));
  const many = views.length > 2;

  if (views.length < 2) return null;

  return (
    <>
      <div role="group" aria-label="Board view" className={clsx("flex shrink-0 rounded-lg border border-line-strong p-0.5 text-[12.5px]", many && "max-sm:hidden")}>
        {options.map(({ id, label, plugin }) => (
          <button
            key={id}
            type="button"
            aria-pressed={view === id}
            onClick={() => onChange(id)}
            className={clsx("min-h-8 rounded-md px-2.5 max-sm:min-h-10", view === id ? "bg-accent-soft text-[#ffb98a]" : "text-muted hover:text-fg")}
          >
            {label}
            {plugin && <span className="text-[11.5px] text-muted"> · plugin</span>}
          </button>
        ))}
      </div>
      {/* On a phone, with more than two, a list: the buttons wouldn't fit. */}
      {many && (
        <Dropdown aria-label="Board view" heading="Board view" value={view} options={options.map((o) => ({ value: o.id, label: o.plugin ? `${o.label} · plugin` : o.label }))} onChange={onChange} className="min-h-10 whitespace-nowrap rounded-full border border-line-strong px-3 text-[12.5px] text-fg-2 sm:hidden">
          {options.find((o) => o.id === view)?.label ?? options[0]?.label} ▾
        </Dropdown>
      )}
    </>
  );
}

const allWorkflows = "all";
const filterKey = (projectId: string) => `stithy.board.workflow.${projectId}`;

/** Which workflow's tasks the board shows: all by default; a link's `?workflow=` shows one. */
function useWorkflowFilter(projectId: string): [string, (id: string) => void] {
  // Not strict: the board is also the backdrop behind a session panel, where its route isn't the match.
  const { workflow } = useSearch({ strict: false });
  const navigate = useNavigate();
  const [chosen, setChosen] = useState(() => localStorage.getItem(filterKey(projectId)) ?? allWorkflows);

  const choose = (id: string) => {
    localStorage.setItem(filterKey(projectId), id);
    setChosen(id);

    if (workflow) void navigate({ to: "/p/$projectId/board", params: { projectId }, replace: true });
  };

  return [workflow ?? chosen, choose];
}

const personKey = (projectId: string) => `stithy.board.person.${projectId}`;

/** Whose tasks the board shows (see `assignedTo`), remembered per project. */
function usePerson(projectId: string): [string, (who: string) => void] {
  const read = () => {
    try {
      return localStorage.getItem(personKey(projectId)) ?? ANYONE;
    } catch {
      return ANYONE;
    }
  };

  const [who, setWho] = useState(read);
  useEffect(() => setWho(read()), [projectId]); // eslint-disable-line react-hooks/exhaustive-deps

  const change = (next: string) => {
    setWho(next);

    try {
      localStorage.setItem(personKey(projectId), next);
    } catch {
      // Only for this visit then.
    }
  };

  return [who, change];
}

/**
 * A filter kept while the tab is open (per project): the search and the label survive going into
 * a task and back, but not into another day, unlike the workflow and the person.
 */
function useKeptForVisit(name: string, projectId: string): [string, (value: string) => void] {
  const key = `stithy.board.${name}.${projectId}`;

  const read = () => {
    try {
      return sessionStorage.getItem(key) ?? "";
    } catch {
      return "";
    }
  };

  const [value, setValue] = useState(read);
  useEffect(() => setValue(read()), [key]); // eslint-disable-line react-hooks/exhaustive-deps

  const change = (next: string) => {
    setValue(next);

    try {
      sessionStorage.setItem(key, next);
    } catch {
      // Only while the board is shown then.
    }
  };

  return [value, change];
}

/** With no board view installed and on: where to get one. */
function NoBoardView() {
  return (
    <div className="mx-3 mt-4 flex flex-col items-start gap-3 rounded-xl border border-line bg-surface px-4 py-4 sm:mx-5">
      <p className="text-[14px] font-semibold">No board view is installed</p>
      <p className="text-[13.5px] text-muted">The board shows its tasks through plugins: Whose turn and Table come with Stithy, and you can add others or your own. None is installed and on for this project.</p>
      <Link to="/marketplace/$category" params={{ category: "board" }} className="inline-flex min-h-9 items-center gap-1.5 rounded-lg bg-accent px-3 text-[13.5px] font-medium text-[#1a0f08] hover:brightness-110 max-sm:min-h-11">
        <Store size={15} aria-hidden="true" /> Board views in the marketplace
      </Link>
    </div>
  );
}

/**
 * The board: its filters, and the view picked (Whose turn, the table, any
 * plugin's). Tasks move by their workflow's buttons; the backlog has its own page.
 */
export function BoardPage() {
  const { projectId } = route.useParams();
  const board = useQuery(boardQuery(projectId));
  const sessions = useQuery(sessionsQuery(projectId));
  const [creating, setCreating] = useState(false);
  const [created, setCreated] = useState<Task | null>(null);
  const [view, setView] = useView();
  const views = useBoardViews(projectId);
  // A view kept from another project, or one gone: the first there is.
  const entry = views.find((v) => v.key === view) ?? views[0];
  const shownView = entry?.key ?? "";
  const pluginView = entry?.plugin;
  const viewsReady = useQuery(pluginViewsQuery(projectId)).isSuccess;
  const [filter, setFilter] = useWorkflowFilter(projectId);

  // Whose tasks: everyone's, yours, a person's or nobody's, when there are people to assign to.
  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user.id;
  const [person, setPerson] = usePerson(projectId);
  const who = people && (person === ANYONE || person === "me" || person === UNASSIGNED || people.some((p) => p.id === person)) ? person : ANYONE;
  const [query, setQuery] = useKeptForVisit("query", projectId);
  const [label, setLabel] = useKeptForVisit("label", projectId);
  const labels = useMemo(() => [...new Set((board.data?.tasks ?? []).flatMap((t) => t.labels))].sort(), [board.data]);
  const chosen = board.data?.workflows.find((w) => w.id === filter);

  const shown = useCallback(
    (t: Task) => {
      const q = query.trim().toLowerCase();

      return (
        (!chosen || (!!board.data && taskWorkflowOf(board.data, t)?.id === chosen.id)) &&
        assignedTo(t, who, me) &&
        (!label || t.labels.includes(label)) &&
        (!q || t.title.toLowerCase().includes(q) || String(t.number) === q.replace(/^#/, "") || (t.external_ref ?? "").toLowerCase().includes(q) || t.labels.some((l) => l.toLowerCase().includes(q)))
      );
    },
    [chosen, board.data, who, me, label, query],
  );

  const field = "min-h-9 whitespace-nowrap rounded-full border border-line-strong px-3 text-[12.5px] text-muted hover:text-fg max-sm:min-h-10";

  // Agents that ask something outside a task (the assistant, a free session): phones have no top bar to say so.
  const asking = (sessions.data?.sessions ?? []).filter((s) => s.state === "waiting" && !s.task_id);

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      {/* Phones have no top bar: the logo, the assistant and the project picker go here. */}
      <div className="sm:hidden">
        <PageHeader title="Board" appTitle phoneAction={<AssistantButton projectId={projectId} inBar />} />
      </div>
      <div className="px-3 pt-3 sm:px-5 empty:hidden">
        <ErrorText error={board.error} />
      </div>
      <ProposalBanner projectId={projectId} />
      {asking.map((s) => (
        <Link
          key={s.id}
          {...(isAssistant(s) ? { to: "/p/$projectId/assistant", params: { projectId } } : { to: "/p/$projectId/sessions/$sessionId", params: { projectId, sessionId: s.id } })}
          className="mx-3 mt-3 flex min-h-14 items-center gap-3 rounded-xl border border-accent bg-[#2a1d12] px-3.5 py-2.5 sm:hidden"
        >
          <span className="size-2.5 shrink-0 rounded-full bg-waiting shadow-[0_0_0_4px_#ffc53d33]" aria-hidden="true" />
          <span className="flex min-w-0 flex-1 flex-col">
            <b className="truncate">{s.title} needs you</b>
            <span className="line-clamp-2 font-mono text-[12px] text-[#cfa98a] [overflow-wrap:anywhere]">{s.activity ?? "waiting"}</span>
          </span>
          <span className="font-bold text-[#ffb98a]">Open</span>
        </Link>
      ))}
      {/* On a phone two rows: the view and the filters scrolling sideways, then the search and "+". */}
      <div className="flex flex-wrap items-center gap-2 px-3 pt-2 sm:gap-3 sm:px-5 sm:pt-3">
        <div className="flex items-center gap-2 sm:contents max-sm:-mx-3 max-sm:w-[calc(100%+1.5rem)] max-sm:overflow-x-auto max-sm:px-3 max-sm:[scrollbar-width:none] max-sm:[&>*]:shrink-0">
        <ViewSwitch view={shownView} views={views} onChange={setView} />
        {pluginView && !own(entry) && <PluginAbout view={pluginView} />}
        {board.data && board.data.workflows.length > 1 && (
          <Dropdown
            aria-label="Workflows shown"
            heading="Workflows"
            value={chosen?.id ?? allWorkflows}
            options={[
              { value: allWorkflows, label: `All ${board.data.workflows.length} workflows` },
              ...board.data.workflows.map((w) => ({ value: w.id, label: w.workflow.name, color: workflowColor(board.data!, w.id) })),
            ]}
            onChange={setFilter}
            className={clsx(field, chosen && "inline-flex items-center gap-1.5")}
            style={chosen ? { color: workflowColor(board.data, chosen.id), borderColor: `${workflowColor(board.data, chosen.id)}59` } : undefined}
          >
            {chosen && <WorkflowMark color={workflowColor(board.data, chosen.id)} />}
            {chosen ? chosen.workflow.name : `All ${board.data.workflows.length} workflows`} ▾
          </Dropdown>
        )}
        <Link
          to="/p/$projectId/workflow"
          params={{ projectId }}
          search={{ workflow: chosen?.id ?? (board.data ? defaultWorkflow(board.data)?.id : undefined) }}
          aria-label={chosen ? "Edit this workflow" : "Edit the workflows"}
          title={chosen ? "Edit this workflow" : "Edit the workflows"}
          className="flex min-h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2 text-[12.5px] text-fg-2 hover:bg-surface-2 hover:text-fg max-sm:min-h-10"
        >
          {/* Named on a phone too: the filters' row scrolls, so the word fits and a bare pencil said little. */}
          <Pencil size={13} aria-hidden="true" /> <span>{chosen ? "Edit this workflow" : "Workflows"}</span>
        </Link>
        {labels.length > 0 && (
          <Dropdown aria-label="Label" heading="Label" value={label} options={[{ value: "", label: "Any label" }, ...labels.map((l) => ({ value: l, label: l }))]} onChange={setLabel} className={clsx(field, label && "border-[#6a3a1c] text-[#ff9a5f]")}>
            Label: {label || "any"} ▾
          </Dropdown>
        )}
        {people && (
          <Dropdown aria-label="Person" heading="Assigned to" value={who} options={personFilterOptions(people, me)} onChange={setPerson} className={clsx(field, who !== ANYONE && "border-[#6a3a1c] text-[#ff9a5f]")}>
            Person: {personFilterName(people, who)} ▾
          </Dropdown>
        )}
        </div>
        <label className="flex min-h-9 min-w-0 flex-[1_1_200px] items-center gap-2 rounded-lg border border-line-strong bg-surface px-2.5 sm:max-w-[300px] max-sm:min-h-10 max-sm:flex-1">
          <Search size={14} className="shrink-0 text-subtle" aria-hidden="true" />
          <input aria-label="Search tasks" placeholder="Search tasks" value={query} onChange={(e) => setQuery(e.target.value)} className="w-full min-w-0 bg-transparent outline-none" />
        </label>
        <span className="flex-1 max-sm:hidden" />
        <button
          type="button"
          onClick={() => setCreating(true)}
          className="flex min-h-9 shrink-0 items-center gap-1.5 rounded-lg bg-accent px-3 text-[13px] font-semibold text-on-accent hover:brightness-110 max-sm:size-10 max-sm:justify-center max-sm:px-0"
        >
          <Plus size={14} aria-hidden="true" /> <span className="max-sm:sr-only">New task</span>
        </button>
      </div>

      {/* A kept filter is easy to forget: what the board leaves out is said above it, undone in a click. */}
      {(who !== ANYONE || label) && (
        <p role="note" className="flex flex-wrap items-center gap-x-2 px-3 pt-2 text-[12.5px] text-muted sm:px-5">
          Showing only {who === ANYONE ? "tasks" : who === "me" ? "your tasks" : who === UNASSIGNED ? "unassigned tasks" : `${people ? personFilterName(people, who) : "their"}'s tasks`}
          {label && ` labelled ${label}`}.
          <button
            type="button"
            onClick={() => {
              setPerson(ANYONE);
              setLabel("");
            }}
            className="text-accent hover:underline"
          >
            Show all
          </button>
        </p>
      )}
      {pluginView ? (
        <PluginFrame key={viewKey(pluginView)} view={pluginView} projectId={projectId} filters={{ workflow: chosen?.id ?? null, person: who === "me" ? (me ?? ANYONE) : who, label, query: query.trim(), tasks: (board.data?.tasks ?? []).flatMap((t) => (shown(t) ? [t.id] : [])) }} onBack={() => setView(BOARD_HOME)} className="min-h-0 flex-1 pt-2" />
      ) : (
        viewsReady && <NoBoardView />
      )}

      <NewTaskDialog
        projectId={projectId}
        workflowId={chosen?.id}
        open={creating}
        onClose={() => setCreating(false)}
        onCreated={(task) => {
          setCreated(task);

          // Created in a workflow the board isn't showing: it shows all of them, so the task is in sight.
          if (chosen && task.workflow_id !== chosen.id) setFilter(allWorkflows);
        }}
      />
      <p role="status" className="sr-only">
        {created ? `Task #${created.number} created` : ""}
      </p>
    </div>
  );
}

/**
 * A workflow change waiting for you (the assistant's): on
 * phones a line above the board, on wider screens a pill above the
 * assistant's button; either opens the card.
 */
function ProposalBanner({ projectId }: { projectId: string }) {
  const view = useQuery(assistantQuery(projectId));
  const [open, setOpen] = useState(false);
  const proposal = view.data?.proposal;
  useEffect(() => {
    if (!open) return;
    const close = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("keydown", close);

    return () => window.removeEventListener("keydown", close);
  }, [open]);
  const board = useQuery(boardQuery(projectId));

  if (!proposal) return null;
  const who = "The assistant";

  // Which workflow it changes, once there are several.
  const target =
    board.data && board.data.workflows.length > 1 && !proposal.new
      ? (board.data.workflows.find((w) => w.id === proposal.workflow_id) ?? defaultWorkflow(board.data))
      : undefined;

  return (
    <div className="mx-3 mt-3 flex flex-col gap-2 sm:absolute sm:right-4 sm:bottom-[4.25rem] sm:z-20 sm:m-0 sm:items-end">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        title={proposal.changes.map((c) => c.what).join(" · ") || undefined}
        className={clsx(
          "flex min-h-10 w-full items-center gap-2 border border-accent bg-[#2a1d12] px-3 py-2 text-left text-[13px] hover:bg-[#33230f]",
          "rounded-lg sm:order-last sm:h-11 sm:w-auto sm:rounded-full sm:px-4 sm:shadow-[0_6px_24px_#0008]",
        )}
      >
        <WorkflowIcon size={15} className="shrink-0 text-accent" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate">
          <b>
            {who} proposes a{!target && <span className="sm:hidden"> workflow</span>} change{target && ` to ${target.workflow.name}`}
          </b>
          {proposal.changes.length > 0 && <span className="text-[#cfa98a] sm:hidden"> · {proposal.changes.map((c) => c.what).join(" · ")}</span>}
        </span>
        <ChevronDown size={15} className={clsx("shrink-0 text-subtle transition sm:rotate-180", open && "rotate-180 sm:rotate-0")} aria-hidden="true" />
      </button>
      {open && (
        <div className="sm:max-h-[70vh] sm:w-[30rem] sm:overflow-auto sm:rounded-xl sm:shadow-[0_12px_40px_#000a]">
          <WorkflowProposalCard key={proposal.created_at} projectId={projectId} proposal={proposal} canApply={view.data?.can_manage ?? false} />
        </div>
      )}
    </div>
  );
}
