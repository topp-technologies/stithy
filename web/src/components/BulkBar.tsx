import { useId, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";

import { api, type Board, type Task } from "../api";
import { startButton } from "../turn";
import { taskWorkflow, taskWorkflowOf } from "../workflows";
import { Dialog, DialogFooter } from "./Dialog";
import { Dropdown } from "./Dropdown";
import { workflowColor } from "./WorkflowTag";
import { Button, ErrorText, Input } from "./ui";

const bar = "min-h-9 rounded-lg border border-line-strong bg-surface-2 px-3 text-[13px] text-fg hover:border-fg-2 disabled:opacity-50";

/**
 * What can be done to several tasks at once, over the selected rows of the table or the
 * backlog: start them, send them to another workflow, add a label, move them to a column
 * (where the workflow allows moving by hand), delete them.
 */
export function BulkBar({ board, selected, onDone, move = true }: { board: Board; selected: Task[]; onDone: () => void; move?: boolean }) {
  const qc = useQueryClient();
  const [labelling, setLabelling] = useState(false);
  const [deleting, setDeleting] = useState(false);

  // One request per task, then the board once.
  const each = useMutation({
    mutationFn: async (call: (t: Task) => Promise<Task | null> | null) => {
      for (const t of selected) await call(t);
    },
    onSettled: () => void qc.invalidateQueries({ queryKey: ["board", board.tasks[0]?.project_id] }),
    onSuccess: onDone,
  });

  const startable = selected.filter((t) => t.state === taskWorkflow(board, t).initial && startButton(board, t));
  const flows = new Set(selected.map((t) => taskWorkflowOf(board, t)?.id));
  const one = flows.size === 1 ? taskWorkflow(board, selected[0]!) : null;
  const labels = [...new Set(board.tasks.flatMap((t) => t.labels))].sort();

  // It floats over the page's foot instead of pushing the list down when the first box is ticked; the spacer keeps the last rows reachable.
  return (
    <>
    <div aria-hidden="true" className="h-20" />
    <div role="region" aria-label="Selected tasks" className="fixed inset-x-3 bottom-[calc(4.75rem+env(safe-area-inset-bottom))] z-30 mx-auto flex max-w-3xl flex-wrap items-center gap-2 rounded-xl border border-[#6a3a1c] bg-panel px-3 py-2 shadow-2xl shadow-black/50 sm:bottom-5">
      <span className="font-semibold text-[#ffb98a]">{selected.length} selected</span>
      {startable.length > 0 && (
      <button
        type="button"
        className={bar}
        title={startable.length < selected.length ? `${selected.length - startable.length} of them can't start: they're past their backlog` : undefined}
        disabled={each.isPending}
        onClick={() => each.mutate((t) => (startable.includes(t) ? api<Task>(`/tasks/${t.id}/buttons/${startButton(board, t)!.id}`, { method: "POST", body: {} }) : null))}
      >
        {/* Of a mixed selection, says how many can start (the others are past their backlog). */}
        {startable.length === selected.length ? (selected.length === 2 ? "Start both" : "Start") : `Start ${startable.length} of ${selected.length}`}
      </button>
      )}
      {board.workflows.length > 1 && (
        <Dropdown
          aria-label="Send to workflow"
          heading="Send to workflow"
          value=""
          // Not the one they all follow already.
          options={board.workflows.filter((w) => !selected.every((t) => taskWorkflowOf(board, t)?.id === w.id)).map((w) => ({ value: w.id, label: w.workflow.name, description: "to its first column", color: workflowColor(board, w.id) }))}
          onChange={(id) => each.mutate((t) => (taskWorkflowOf(board, t)?.id === id ? null : api<Task>(`/tasks/${t.id}/workflow`, { method: "POST", body: { workflow_id: id } })))}
          className={bar}
        >
          Send to workflow…
        </Dropdown>
      )}
      <button type="button" className={bar} onClick={() => setLabelling(true)}>
        Labels…
      </button>
      {move && one?.free_moves && (
        <Dropdown
          aria-label="Move to"
          heading="Move to"
          value=""
          options={one.states.map((s) => ({ value: s.id, label: s.name }))}
          onChange={(state) => each.mutate((t) => (t.state === state ? null : api<Task>(`/tasks/${t.id}/move`, { method: "POST", body: { state } })))}
          className={bar}
        >
          Move to…
        </Dropdown>
      )}
      <button type="button" className={bar} onClick={() => setDeleting(true)}>
        Delete
      </button>
      <span className="flex-1" />
      <button type="button" onClick={onDone} className="min-h-9 px-2 text-[13px] text-muted hover:text-fg">
        Clear
      </button>
      <div className="basis-full empty:hidden">
        <ErrorText error={each.error} />
      </div>
      <LabelDialog
        open={labelling}
        count={selected.length}
        known={labels}
        onClose={() => setLabelling(false)}
        onAdd={(label) => {
          setLabelling(false);
          each.mutate((t) => (t.labels.includes(label) ? null : api<Task>(`/tasks/${t.id}`, { method: "PATCH", body: { labels: [...t.labels, label] } })));
        }}
      />
      <Dialog open={deleting} onClose={() => setDeleting(false)} title={`Delete ${selected.length} ${selected.length === 1 ? "task" : "tasks"}?`}>
        <p className="pb-2 text-[13.5px] text-fg-2">
          {selected.length === 1 ? "Its worktree stays; its documents, notes and timeline go." : "Their worktrees stay; their documents, notes and timelines go."}
        </p>
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setDeleting(false)}>{selected.length === 1 ? "Keep it" : "Keep them"}</Button>
            <Button
              variant="danger"
              onClick={() => {
                setDeleting(false);
                each.mutate((t) => api<null>(`/tasks/${t.id}`, { method: "DELETE" }));
              }}
            >
              Delete
            </Button>
          </div>
        </DialogFooter>
      </Dialog>
    </div>
    </>
  );
}

function LabelDialog({ open, count, known, onClose, onAdd }: { open: boolean; count: number; known: string[]; onClose: () => void; onAdd: (label: string) => void }) {
  const [label, setLabel] = useState("");
  const list = useId();

  return (
    <Dialog open={open} onClose={onClose} title={`Add a label to ${count} ${count === 1 ? "task" : "tasks"}`}>
      <form
        onSubmit={(e) => {
          e.preventDefault();

          if (label.trim()) onAdd(label.trim());
          setLabel("");
        }}
        className="flex flex-col gap-3"
      >
        <Input aria-label="Label" list={list} value={label} onChange={(e) => setLabel(e.target.value)} placeholder="e.g. api" autoFocus />
        <datalist id={list}>
          {known.map((l) => (
            <option key={l} value={l} />
          ))}
        </datalist>
        <div className="flex justify-end">
          <Button type="submit" variant="primary" disabled={!label.trim()}>
            Add
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
