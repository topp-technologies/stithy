import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { DndContext, KeyboardSensor, PointerSensor, TouchSensor, useDraggable, useDroppable, useSensor, useSensors, type DragEndEvent } from "@dnd-kit/core";
import clsx from "clsx";
import { GripVertical, ListFilter, Plus, Search } from "lucide-react";

import type { Board, Task } from "../../api";
import { sessionQuery } from "../../auth";
import { ANYONE, assignedTo, personFilterOptions, usePeople } from "../../components/Assignee";
import { BulkBar } from "../../components/BulkBar";
import { Dialog, DialogFooter } from "../../components/Dialog";
import { LabelList } from "../../components/Labels";
import { WorkflowMark, WorkflowTag, workflowColor } from "../../components/WorkflowTag";
import { NewTaskDialog } from "../../components/NewTaskDialog";
import { ErrorText, timeAgo } from "../../components/ui";
import { boardQuery, useMoveTask } from "../../queries";
import { byOrder, startButton } from "../../turn";
import { taskWorkflow, taskWorkflowOf } from "../../workflows";
import { usePress } from "../../pages/WhoseTurn";
import { frame } from "../frame";

/** Kept in this browser by the plugin's frame (`stithy.keep`): when the imports were last sorted. */
const SEEN = "seen";
const WEEK = 7 * 86_400;

type Age = "" | "week" | "old";

/** Where a task came from, as the facet names it. */
const sourceName = (source: string) => ({ manual: "Written here", jira: "Jira", jira_dc: "Jira", github: "GitHub", gitlab: "GitLab", automation: "Automations" })[source] ?? source;

/**
 * The backlog, the Backlog plugin's page: every task waiting in its workflow's first column,
 * across workflows, in your order (drag to reorder; the board's "Up next" reads it), with what
 * was imported since you last looked apart, facets, search and bulk actions.
 */
export function BacklogPage({ projectId }: { projectId: string }) {
  const board = useQuery(boardQuery(projectId));

  return (
    <div className="flex h-dvh min-h-0 flex-col bg-bg text-[14px]">
      <ErrorText error={board.error} />
      {board.data && <BacklogBody projectId={projectId} board={board.data} />}
    </div>
  );
}

function BacklogBody({ projectId, board }: { projectId: string; board: Board }) {
  const move = useMoveTask();
  const { press, busy, dialog } = usePress();
  const [query, setQuery] = useState("");
  const [workflow, setWorkflow] = useState("");
  const [source, setSource] = useState("");
  const [age, setAge] = useState<Age>("");
  const [label, setLabel] = useState("");
  // Whose: only with people to assign to (see `assignedTo`).
  const [person, setPerson] = useState(ANYONE);
  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user.id;
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [creating, setCreating] = useState(false);
  // Below the wide layout the facets are a button away, all of them, not only two.
  const [filtering, setFiltering] = useState(false);
  const [showAll, setShowAll] = useState(false);
  // Imports since you last said they are sorted; the first time, those of the last week.
  const [seen, setSeen] = useState(() => Number(frame().kept(SEEN) ?? 0) || Date.now() / 1000 - WEEK);
  const now = Date.now() / 1000;

  const backlog = useMemo(() => board.tasks.filter((t) => t.state === taskWorkflow(board, t).initial).sort(byOrder), [board]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();

    return backlog.filter(
      (t) =>
        (!workflow || taskWorkflowOf(board, t)?.id === workflow) &&
        (!source || sourceName(t.source) === source) &&
        (!label || t.labels.includes(label)) &&
        (!people || assignedTo(t, person, me)) &&
        (age !== "week" || now - t.created_at < WEEK) &&
        (age !== "old" || now - t.created_at > 90 * 86_400) &&
        (!q || t.title.toLowerCase().includes(q) || String(t.number) === q.replace(/^#/, "") || (t.external_ref ?? "").toLowerCase().includes(q) || t.labels.some((l) => l.toLowerCase().includes(q))),
    );
  }, [backlog, board, query, workflow, source, label, person, people, me, age, now]);

  const toSort = shown.filter((t) => t.source !== "manual" && t.created_at > seen);
  const ordered = shown.filter((t) => !toSort.includes(t));
  const first = backlog[0]?.position ?? 1;
  const last = backlog.at(-1)?.position ?? 0;
  const top = (t: Task) => move.mutate({ id: t.id, state: t.state, position: first - 1 });
  const bottom = (t: Task) => move.mutate({ id: t.id, state: t.state, position: last + 1 });

  const markSorted = () => {
    const at = Math.floor(Date.now() / 1000);
    void frame().keep(SEEN, String(at));
    setSeen(at);
  };

  const toggle = (id: string) => setSelected((s) => (s.has(id) ? new Set([...s].filter((x) => x !== id)) : new Set([...s, id])));

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 6 } }),
    useSensor(TouchSensor, { activationConstraint: { delay: 200, tolerance: 6 } }),
    useSensor(KeyboardSensor),
  );

  // Dropped on a row: above it or below it, by where the dragged row's middle is.
  const onDragEnd = ({ active, over }: DragEndEvent) => {
    const task = backlog.find((t) => `task:${t.id}` === active.id);
    const target = backlog.find((t) => `before:${t.id}` === over?.id);

    if (!task || !target || !over || task.id === target.id) return;
    const rest = ordered.filter((t) => t.id !== task.id);
    const idx = rest.findIndex((t) => t.id === target.id);
    const dragged = active.rect.current.translated;
    const below = !!dragged && dragged.top + dragged.height / 2 > over.rect.top + over.rect.height / 2;
    const [a, b] = below ? [rest[idx], rest[idx + 1]] : [rest[idx - 1], rest[idx]];
    const position = a && b ? (a.position + b.position) / 2 : a ? a.position + 1 : b!.position - 1;

    move.mutate({ id: task.id, state: task.state, position });
  };

  const facet = (name: string, value: string, set: (v: string) => void, options: [string, string, number, string?][]) => (
    <div className="flex flex-col">
      <p className="px-2 pt-3 pb-1 text-[11.5px] tracking-[0.06em] text-subtle uppercase">{name}</p>
      {options.map(([v, label, n, color]) => (
        <button
          key={v || "all"}
          type="button"
          aria-pressed={value === v}
          onClick={() => set(value === v ? "" : v)}
          className={clsx("flex min-h-8 items-center justify-between gap-2 rounded-md px-2 text-left text-[13px]", value === v ? "bg-surface-2 text-fg" : "text-fg-2 hover:bg-surface")}
        >
          <span className="flex min-w-0 items-center gap-2">
            {color && <WorkflowMark color={color} />}
            <span className="truncate">{label}</span>
          </span>
          <span className="font-mono text-[12px] text-subtle">{n}</span>
        </button>
      ))}
    </div>
  );

  const count = (f: (t: Task) => boolean) => backlog.filter(f).length;
  const sources = [...new Set(backlog.map((t) => sourceName(t.source)))].sort();
  const labels = [...new Set(backlog.flatMap((t) => t.labels))].sort();
  const limit = showAll ? ordered.length : 50;

  const filters = (
    <>
      {board.workflows.length > 1 &&
        facet(
          "Workflow",
          workflow,
          setWorkflow,
          board.workflows.map((w) => [w.id, w.workflow.name, count((t) => taskWorkflowOf(board, t)?.id === w.id), workflowColor(board, w.id)]),
        )}
      {facet("Source", source, setSource, sources.map((s) => [s, s, count((t) => sourceName(t.source) === s)]))}
      {facet("Age", age, (v) => setAge(v === "week" || v === "old" ? v : ""), [
        ["week", "This week", count((t) => now - t.created_at < WEEK)],
        ["old", "Older than 3 months", count((t) => now - t.created_at > 90 * 86_400)],
      ])}
      {labels.length > 0 && facet("Label", label, setLabel, labels.map((l) => [l, l, count((t) => t.labels.includes(l))]))}
      {people &&
        facet(
          "Person",
          person,
          setPerson,
          personFilterOptions(people, me).flatMap((o): [string, string, number][] => (o.value === ANYONE ? [] : [[o.value, o.label, count((t) => assignedTo(t, o.value, me))]])),
        )}
    </>
  );

  const shownFilters = [workflow, source, age, label, person === ANYONE ? "" : person].filter(Boolean).length;

  const row = (t: Task, rank: number | null) => {
    const start = startButton(board, t);

    return (
      <>
        <input type="checkbox" aria-label={`Select #${t.number}`} checked={selected.has(t.id)} onChange={() => toggle(t.id)} className="size-4 shrink-0 accent-accent" />
        {rank !== null && <span className="w-7 shrink-0 text-right font-mono text-[12px] text-subtle">{rank}.</span>}
        <span className="flex min-w-0 flex-1 flex-col gap-0.5 sm:flex-row sm:items-center sm:gap-2">
          {/* On a phone: the title on up to two lines, then its tags wrapping under it, with Start at their end. */}
          <button type="button" onClick={() => void frame().open(t.id)} className="min-w-0 text-left text-fg hover:underline sm:truncate max-sm:line-clamp-2">
            <span className="font-mono text-[12px] text-subtle">#{t.number}</span> {t.title}
          </button>
          <span className="flex min-w-0 items-center gap-2 text-[12px] text-subtle sm:ml-auto sm:shrink-0 max-sm:flex-wrap max-sm:gap-y-1.5">
            <WorkflowTag board={board} task={t} className="min-w-0" />
            {t.external_ref && <span className="shrink-0 rounded-full bg-surface-2 px-2 py-px text-muted">{t.external_ref}</span>}
            <LabelList labels={t.labels} className="max-sm:flex-wrap" />
            <span className="shrink-0 sm:w-8 sm:text-right">{timeAgo(t.created_at)}</span>
            {start && (
              <button type="button" disabled={busy} onClick={() => press(t, start)} className="min-h-10 shrink-0 rounded-md border border-line-strong px-2.5 text-[12.5px] text-fg hover:border-fg-2 sm:hidden max-sm:ml-auto">
                {start.label}
              </button>
            )}
          </span>
        </span>
        {rank === null && (
          <>
            <button type="button" onClick={() => top(t)} className="min-h-8 shrink-0 rounded-md border border-line-strong px-2.5 text-[12.5px] text-fg-2 hover:border-fg-2">
              Top
            </button>
            <button type="button" onClick={() => bottom(t)} className="min-h-8 shrink-0 rounded-md border border-line-strong px-2.5 text-[12.5px] text-fg-2 hover:border-fg-2 max-sm:hidden">
              Bottom
            </button>
          </>
        )}
        {start && (
          <button type="button" disabled={busy} onClick={() => press(t, start)} className="min-h-8 shrink-0 rounded-md border border-line-strong px-2.5 text-[12.5px] text-fg hover:border-fg-2 max-sm:hidden">
            {start.label}
          </button>
        )}
      </>
    );
  };

  return (
    <div className="relative flex min-h-0 flex-1 overflow-auto px-3 pt-3 pb-6 sm:px-5">
      <div className="mx-auto flex w-full max-w-[1400px] items-start gap-5">
        <aside aria-label="Filters" className="sticky top-0 w-60 shrink-0 max-lg:hidden">
          {filters}
        </aside>
        <div className="flex min-w-0 flex-1 flex-col gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="flex-1 max-sm:hidden" />
            <label className="flex min-h-9 min-w-0 flex-[1_1_220px] items-center gap-2 rounded-lg border border-line-strong bg-surface px-2.5 sm:max-w-[300px]">
              <Search size={14} className="shrink-0 text-subtle" aria-hidden="true" />
              <input aria-label="Search the backlog" placeholder="Search the backlog" value={query} onChange={(e) => setQuery(e.target.value)} className="w-full min-w-0 bg-transparent outline-none" />
            </label>
            <button
              type="button"
              onClick={() => setFiltering(true)}
              className={clsx("flex min-h-9 items-center gap-1.5 rounded-full border px-3 text-[12.5px] lg:hidden max-sm:min-h-10", shownFilters > 0 ? "border-accent text-fg" : "border-line-strong text-muted")}
            >
              <ListFilter size={14} aria-hidden="true" /> Filters{shownFilters > 0 ? ` · ${shownFilters}` : ""}
            </button>
            <button type="button" onClick={() => setCreating(true)} className="flex min-h-9 items-center gap-1.5 rounded-lg bg-accent px-3 text-[13px] font-semibold text-on-accent hover:brightness-110">
              <Plus size={14} aria-hidden="true" /> New task
            </button>
          </div>
          <ErrorText error={move.error} onForce={() => move.variables && move.mutate({ ...move.variables, past_gates: true })} onDismiss={() => move.reset()} busy={move.isPending} />

          {toSort.length > 0 && (
            <section aria-label="To sort" className="overflow-hidden rounded-xl border border-[#4a3a1c] bg-rail">
              <div className="flex flex-wrap items-baseline gap-2 border-b border-line px-3 py-2.5">
                <span className="font-semibold text-waiting">To sort</span>
                <span className="text-[12px] text-subtle">{toSort.length} imported since you last looked; they stay at the end of your order unless you place them</span>
                <span className="flex-1" />
                <button type="button" onClick={markSorted} className="min-h-8 rounded-md border border-line-strong px-2.5 text-[12.5px] text-fg-2 hover:border-fg-2">
                  Done sorting
                </button>
              </div>
              <ul>
                {toSort.map((t) => (
                  <li key={t.id} className="flex items-center gap-2.5 border-b border-line px-3 py-2 last:border-b-0">
                    {row(t, null)}
                  </li>
                ))}
              </ul>
            </section>
          )}

          <section aria-label="Your order" className="overflow-hidden rounded-xl border border-line bg-rail">
            <div className="flex flex-wrap items-baseline gap-2 border-b border-line px-3 py-2.5">
              <span className="font-semibold">Your order</span>
              <span className="text-[12px] text-subtle">{ordered.length} · drag to reorder; the board&apos;s Up next shows the top</span>
            </div>
            {ordered.length === 0 ? (
              <p className="px-3 py-6 text-center text-subtle">{backlog.length ? "No task matches." : "The backlog is empty."}</p>
            ) : (
              <DndContext sensors={sensors} onDragEnd={onDragEnd}>
                <ul>
                  {ordered.slice(0, limit).map((t, i) => (
                    <SortableRow key={t.id} task={t}>
                      {row(t, i + 1)}
                    </SortableRow>
                  ))}
                </ul>
              </DndContext>
            )}
            {ordered.length > limit && (
              <button type="button" onClick={() => setShowAll(true)} className="w-full px-3 py-2.5 text-left text-[13px] text-[#ff9a5f] hover:text-[#ffb98a]">
                {ordered.length - limit} more · Show all
              </button>
            )}
          </section>
          {selected.size > 0 && <BulkBar board={board} selected={board.tasks.filter((t) => selected.has(t.id))} onDone={() => setSelected(new Set())} move={false} />}
        </div>
      </div>
      <Dialog open={filtering} onClose={() => setFiltering(false)} title="Filters">
        <div aria-label="Filters" role="group" className="-mt-3 flex flex-col">
          {filters}
        </div>
        <DialogFooter>
          <button type="button" onClick={() => setFiltering(false)} className="min-h-10 rounded-lg bg-accent px-4 text-[13px] font-semibold text-on-accent hover:brightness-110">
            Done
          </button>
        </DialogFooter>
      </Dialog>
      <NewTaskDialog projectId={projectId} workflowId={workflow || undefined} open={creating} onClose={() => setCreating(false)} onCreated={() => undefined} attach={false} />
      {dialog}
    </div>
  );
}

/** A row of "Your order": dragged by its handle, and a place to drop another row above or below. */
function SortableRow({ task, children }: { task: Task; children: React.ReactNode }) {
  const drag = useDraggable({ id: `task:${task.id}` });
  const drop = useDroppable({ id: `before:${task.id}` });

  const style = drag.transform ? { transform: `translate3d(0, ${drag.transform.y}px, 0)`, zIndex: 20, position: "relative" as const } : undefined;

  return (
    <li
      ref={(el) => {
        drag.setNodeRef(el);
        drop.setNodeRef(el);
      }}
      style={style}
      className={clsx(
        "flex items-center gap-2.5 border-b border-line bg-rail px-3 py-2 last:border-b-0",
        drag.isDragging && "opacity-80 shadow-lg",
        drop.isOver && !drag.isDragging && "shadow-[inset_0_2px_0_var(--color-accent)]",
      )}
    >
      <button type="button" aria-label={`Drag #${task.number}`} {...drag.listeners} {...drag.attributes} className="-ml-1 flex size-7 shrink-0 cursor-grab touch-none items-center justify-center text-[#6b6257] hover:text-fg">
        <GripVertical size={15} aria-hidden="true" />
      </button>
      {children}
    </li>
  );
}
