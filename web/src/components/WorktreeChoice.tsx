import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import type { Task, WorktreeChoice } from "../api";
import { boardQuery, useSetTaskWorktree, worktreesQuery } from "../queries";
import { heldWorktrees, worktreeLabel } from "../worktree";
import { Dialog } from "./Dialog";
import { Button, ErrorText, Field, Input, Select } from "./ui";
import { isDone } from "../workflows";

/**
 * Where a task's work happens: a new worktree (created when work starts) or
 * an existing one no other task holds. Either way on the task's own branch.
 */
export function WorktreeChoiceFields({
  projectId,
  taskId,
  defaultBranch,
  value,
  onChange,
}: {
  projectId: string;
  taskId?: string;
  /** Shown as the branch placeholder, e.g. `task-3-fix-login`. */
  defaultBranch: string;
  value: WorktreeChoice;
  onChange: (choice: WorktreeChoice) => void;
}) {
  const worktrees = useQuery(worktreesQuery(projectId));
  const board = useQuery(boardQuery(projectId));
  const data = board.data;
  const held = heldWorktrees(data?.tasks ?? [], (t) => !!data && isDone(data, t), taskId);
  const free = (worktrees.data ?? []).filter((w) => !held.has(w.id));
  const firstFree = free[0]?.id;

  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="mb-1.5 text-subtle">Worktree</legend>
      <label className="flex items-start gap-2.5">
        <input
          type="radio"
          name="wt-mode"
          checked={value.mode === "new"}
          onChange={() => onChange({ mode: "new", branch: value.branch })}
          className="mt-1 accent-accent"
        />
        <span>
          New worktree <span className="text-subtle">— created when work starts</span>
        </span>
      </label>
      <label className="flex items-start gap-2.5">
        <input
          type="radio"
          name="wt-mode"
          checked={value.mode === "existing"}
          disabled={!firstFree}
          onChange={() => firstFree && onChange({ mode: "existing", worktree_id: firstFree, branch: value.branch })}
          className="mt-1 accent-accent"
        />
        <span className={firstFree ? undefined : "text-subtle"}>
          Reuse a worktree {!firstFree && <span className="text-subtle">— all are in use by other tasks</span>}
        </span>
      </label>
      {value.mode === "existing" && (
        <Select
          aria-label="Worktree to reuse"
          value={value.worktree_id}
          onChange={(e) => onChange({ ...value, worktree_id: e.target.value })}
        >
          {(worktrees.data ?? []).map((w) => {
            const holder = held.get(w.id);

            return (
              <option key={w.id} value={w.id} disabled={!!holder}>
                {worktreeLabel(w)}
                {holder ? ` — task #${holder.number}` : ""}
              </option>
            );
          })}
        </Select>
      )}
      <Field
        label="Branch"
        htmlFor="wt-branch"
        hint={
          value.mode === "existing"
            ? "Checked out in the chosen worktree (created from the default branch if new). The worktree needs to be free of uncommitted changes."
            : "Created together with the worktree."
        }
      >
        <Input
          id="wt-branch"
          value={value.branch ?? ""}
          onChange={(e) => onChange({ ...value, branch: e.target.value || undefined })}
          placeholder={defaultBranch}
          className="font-mono"
        />
      </Field>
    </fieldset>
  );
}

export function TaskWorktreeDialog({
  open,
  onClose,
  task,
  defaultBranch,
}: {
  open: boolean;
  onClose: () => void;
  task: Task;
  defaultBranch: string;
}) {
  const set = useSetTaskWorktree();
  const [choice, setChoice] = useState<WorktreeChoice>({ mode: "new" });
  useEffect(() => {
    if (open) {
      setChoice(
        task.worktree_id
          ? { mode: "existing", worktree_id: task.worktree_id, branch: task.branch ?? undefined }
          : { mode: "new", branch: task.branch ?? undefined },
      );
      set.reset();
    }
    // Only when opening.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  return (
    <Dialog open={open} onClose={onClose} title={`Worktree for #${task.number}`}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          set.mutate({ id: task.id, choice }, { onSuccess: onClose });
        }}
        className="flex flex-col gap-4"
      >
        <WorktreeChoiceFields
          projectId={task.project_id}
          taskId={task.id}
          defaultBranch={defaultBranch}
          value={choice}
          onChange={setChoice}
        />
        <ErrorText error={set.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={set.isPending}>
            Save
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

