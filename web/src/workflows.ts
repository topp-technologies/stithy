import type { Board, ProjectWorkflow, Task, Workflow } from "./api";

/** The project's default workflow (tasks without one of their own are in it). */
export function defaultWorkflow(board: Board): ProjectWorkflow | undefined {
  return board.workflows.find((w) => w.is_default) ?? board.workflows[0];
}

/** Which of the project's workflows the task is in. */
export function taskWorkflowOf(board: Board, task: Pick<Task, "workflow_id">): ProjectWorkflow | undefined {
  return board.workflows.find((w) => w.id === task.workflow_id) ?? defaultWorkflow(board);
}

/** The definition of the task's workflow, for its states and buttons. */
export function taskWorkflow(board: Board, task: Pick<Task, "workflow_id">): Workflow {
  return taskWorkflowOf(board, task)?.workflow ?? board.workflow;
}

/** The tasks on the board of workflow `id`. */
export function tasksOf(board: Board, id: string): Task[] {
  const fallback = defaultWorkflow(board)?.id;

  return board.tasks.filter((t) => (t.workflow_id ?? fallback) === id);
}

/** The name of the task's state in its own workflow. */
export function stateName(board: Board, task: Pick<Task, "workflow_id" | "state">): string {
  return taskWorkflow(board, task).states.find((s) => s.id === task.state)?.name ?? task.state;
}

/** Whether the task is in its workflow's last state (done). */
export function isDone(board: Board, task: Task): boolean {
  return taskWorkflow(board, task).states.at(-1)?.id === task.state;
}
