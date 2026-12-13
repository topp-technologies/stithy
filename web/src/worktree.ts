import type { Task, Worktree } from "./api";

/** The worktree's folder name, e.g. `ws-01` or `task-3-fix-login`. */
export function folderName(wt: Pick<Worktree, "path">): string {
  return wt.path.replace(/\/+$/, "").split("/").pop() ?? wt.path;
}

/** "folder · branch" for pickers and lists. */
export function worktreeLabel(wt: Worktree): string {
  const branch = wt.branch ?? "detached";
  const folder = folderName(wt);

  return folder === branch ? folder : `${folder} · ${branch}`;
}

/** Ids of worktrees held by tasks other than `except`; tasks in the last state have released theirs. */
export function heldWorktrees(tasks: Task[], done: (t: Task) => boolean, except?: string): Map<string, Task> {
  const held = new Map<string, Task>();

  for (const t of tasks) {
    if (t.id !== except && t.worktree_id && !done(t)) held.set(t.worktree_id, t);
  }

  return held;
}

/** Default branch (and folder) name for a task's work, mirroring the server. */
export function taskBranchName(number: number, title: string): string {
  let slug = "";

  for (const c of title) {
    if (/[A-Za-z0-9]/.test(c)) slug += c.toLowerCase();
    else if (slug && !slug.endsWith("-")) slug += "-";

    if (slug.length >= 30) break;
  }

  return `task-${number}-${slug.replace(/-+$/, "")}`;
}
