import { useEffect, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { ChevronRight } from "lucide-react";

import type { Task, WorktreeChoice } from "../api";
import { boardQuery, useAddTaskFiles, useCreateTask } from "../queries";
import { taskBranchName } from "../worktree";
import { defaultWorkflow } from "../workflows";
import { sessionQuery } from "../auth";
import { assigneeOptions, usePeople } from "./Assignee";
import { AttachButton, AttachmentList, useAttachments } from "./Attachments";
import { Dropdown } from "./Dropdown";
import { WorkflowMark, workflowColor } from "./WorkflowTag";
import { Dialog, DialogFooter } from "./Dialog";
import { LabelEditor } from "./Labels";
import { WorktreeChoiceFields } from "./WorktreeChoice";
import { Button, ErrorText, Field, Input, Textarea } from "./ui";

/**
 * `initialTitle`: prefills the title, e.g. with what was typed in the command palette.
 * `onCreated`: shows where the new task went. `workflowId`: the workflow
 * picked to begin with (the board's it was opened from), else the default.
 */
export function NewTaskDialog({
  projectId,
  workflowId,
  open,
  onClose,
  initialTitle,
  onCreated,
  attach = true,
}: {
  projectId: string;
  workflowId?: string;
  open: boolean;
  onClose: () => void;
  initialTitle?: string;
  onCreated?: (task: Task) => void;
  /** Files may be attached (not in a plugin's frame, which can't upload them; they're added on the task's page). */
  attach?: boolean;
}) {
  const create = useCreateTask(projectId);
  const addFiles = useAddTaskFiles();
  const files = useAttachments(projectId);
  const board = useQuery(boardQuery(projectId));
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [labels, setLabels] = useState<string[]>([]);
  const [worktree, setWorktree] = useState<WorktreeChoice>({ mode: "new" });
  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user.id;
  const [assignee, setAssignee] = useState("");
  const workflows = board.data?.workflows ?? [];
  const fallback = workflowId ?? (board.data ? defaultWorkflow(board.data)?.id : undefined);
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const workflow = picked ?? fallback;
  useEffect(() => {
    if (open && initialTitle) setTitle(initialTitle);
  }, [open, initialTitle]);
  // Each opening starts from the board's workflow.
  useEffect(() => {
    if (open) setPicked(undefined);
  }, [open]);
  const nextNumber = Math.max(0, ...(board.data?.tasks ?? []).map((t) => t.number)) + 1;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    // The default (a new worktree once work starts) needs no request field.
    const choice = worktree.mode === "existing" || worktree.branch ? worktree : undefined;
    create.mutate(
      {
        title,
        description,
        labels,
        worktree: choice,
        workflow_id: workflows.length > 1 ? workflow : undefined,
        assignee_id: people && assignee ? assignee : undefined,
      },
      {
        onSuccess: (task) => {
          if (files.ids.length) addFiles.mutate({ taskId: task.id, uploads: files.ids });
          files.clear();
          setTitle("");
          setDescription("");
          setLabels([]);
          setAssignee("");
          setWorktree({ mode: "new" });
          onClose();
          onCreated?.(task);
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title="New task" wide>
      <form onSubmit={submit} className="flex flex-col gap-4" {...(attach ? files.dropProps : undefined)}>
        <Field label="Title" htmlFor="task-title">
          <Input id="task-title" required autoFocus value={title} onChange={(e) => setTitle(e.target.value)} />
        </Field>
        <Field label="Description" htmlFor="task-description" hint="Markdown. Agents get it with the task.">
          <Textarea
            id="task-description"
            rows={6}
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            onPaste={attach ? files.onPaste : undefined}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
            }}
            className={files.dragging ? "!border-accent" : undefined}
          />
        </Field>
        {attach && (
          <div className="-mt-2 flex items-start gap-2">
            <AttachButton onFiles={files.add} disabled={files.full} className="-ml-1.5" labelled />
            {files.items.length === 0 && <span className="pt-2 text-[12px] text-subtle pointer-coarse:hidden">or paste or drop them here</span>}
            <AttachmentList items={files.items} onRemove={files.remove} className="pt-0.5" />
          </div>
        )}
        {people && (
          <Field label="Assign to" htmlFor="task-assignee">
            <Dropdown id="task-assignee" value={assignee} options={assigneeOptions(people, me)} onChange={setAssignee} />
          </Field>
        )}
        {workflows.length > 1 && (
          <fieldset className="flex flex-col gap-1.5">
            <legend className="mb-1.5 text-[13px] text-muted">Workflow</legend>
            <div role="radiogroup" aria-label="Workflow" className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {workflows.map((w) => {
                const on = w.id === workflow;

                return (
                  <button
                    key={w.id}
                    type="button"
                    role="radio"
                    aria-checked={on}
                    onClick={() => setPicked(w.id)}
                    className={clsx(
                      "flex min-h-11 flex-col gap-0.5 rounded-lg border px-3 py-2 text-left",
                      on ? "border-accent bg-accent-soft" : "border-line-strong hover:border-muted",
                    )}
                  >
                    <span className="flex items-center gap-2 font-medium text-fg">
                      <WorkflowMark color={workflowColor({ workflows }, w.id)} />
                      {w.workflow.name}
                      {w.is_default && <span className="ml-1.5 text-[11px] font-normal text-subtle"><span className="sr-only">, the </span>default</span>}
                    </span>
                    <span className="truncate text-[12px] text-muted">{w.workflow.states.map((s) => s.name).join(" → ")}</span>
                  </button>
                );
              })}
            </div>
            {!!workflowId && workflow !== workflowId && (
              <p className="text-[12px] text-subtle">
                The task goes in {workflows.find((w) => w.id === workflow)?.workflow.name ?? "the chosen workflow"}; the board then shows all workflows.
              </p>
            )}
          </fieldset>
        )}
        <Field label="Labels" htmlFor="task-labels" hint="Enter or a comma adds one; scope::value shows as a two-part badge.">
          <LabelEditor
            id="task-labels"
            value={labels}
            onChange={setLabels}
            suggestions={[...new Set((board.data?.tasks ?? []).flatMap((t) => t.labels))].sort()}
          />
        </Field>
        {/* Rarely changed: folded, saying what happens unless it is opened. */}
        <details className="group rounded-lg border border-line px-3 py-2" open={worktree.mode === "existing" || !!worktree.branch || undefined}>
          <summary className="flex min-h-8 cursor-pointer items-center gap-1.5 text-[13px] text-muted select-none hover:text-fg max-sm:min-h-10">
            <ChevronRight size={14} className="shrink-0 transition-transform group-open:rotate-90" aria-hidden="true" />
            <span className="min-w-0 truncate">
              Worktree and branch
              <span className="text-subtle">
                {" "}
                · {worktree.mode === "existing" ? "an existing worktree" : `a new worktree on ${worktree.branch || (title.trim() ? taskBranchName(nextNumber, title) : `task-${nextNumber}-…`)}`}
              </span>
            </span>
          </summary>
          <div className="mt-3 flex flex-col gap-4">
            <WorktreeChoiceFields
              projectId={projectId}
              defaultBranch={title.trim() ? taskBranchName(nextNumber, title) : `task-${nextNumber}-…`}
              value={worktree}
              onChange={setWorktree}
            />
          </div>
        </details>
        <ErrorText error={create.error} />
        <DialogFooter>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={create.isPending || !title.trim() || files.blocked}>
            Create task
          </Button>
        </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}
