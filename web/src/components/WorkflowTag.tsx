import clsx from "clsx";
import { Workflow as WorkflowIcon } from "lucide-react";

import type { Board, ProjectWorkflow, Task } from "../api";
import { taskWorkflowOf } from "../workflows";

/**
 * A colour per workflow, by its place in the project's list. Hues the board's own signals leave
 * free: waiting is yellow, stuck red, working and done green, the accent orange.
 */
export const WORKFLOW_COLORS = ["#7fb2ff", "#b69cff", "#f28dc6", "#5ccfe6", "#a3b8cc"];

export function workflowColor(board: { workflows: ProjectWorkflow[] }, workflowId: string | undefined): string {
  const index = Math.max(
    board.workflows.findIndex((w) => w.id === workflowId),
    0,
  );

  return WORKFLOW_COLORS[index % WORKFLOW_COLORS.length]!;
}

/** The workflow icon in the workflow's colour, before its name in pickers and filters: labels have dots. */
export function WorkflowMark({ color, size = 12 }: { color: string; size?: number }) {
  return <WorkflowIcon size={size} className="shrink-0" style={{ color }} aria-hidden="true" />;
}

/**
 * The task's workflow: a square chip tinted in its colour, with the workflow icon. Labels are round
 * and grey with a dot, the column a round filled pill, so a workflow "Feature" and a label "feature"
 * don't look alike.
 */
export function WorkflowTag({ board, task, className }: { board: Board; task: Pick<Task, "workflow_id">; className?: string }) {
  const flow = taskWorkflowOf(board, task);

  if (!flow) return null;
  const color = workflowColor(board, flow.id);

  return (
    <span
      data-workflow={flow.workflow.name}
      className={clsx("inline-flex max-w-full shrink-0 items-center gap-1 rounded-[4px] px-1.5 py-px font-sans leading-tight font-medium", className)}
      style={{ color, background: `${color}26` }}
    >
      <WorkflowMark color={color} size={11} />
      <span className="truncate">{flow.workflow.name}</span>
    </span>
  );
}
