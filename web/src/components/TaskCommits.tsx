import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CircleAlert } from "lucide-react";

import type { Commit, Workflow } from "../api";
import { changesQuery } from "../queries";
import { CommitDialog, CommitList } from "./ChangesView";

/**
 * The commits on the task's branch, newest first: which are pushed, and
 * each one's message and diff. Uncommitted changes are pointed out while
 * the commits are being checked (`checking`), as they won't be pushed.
 */
export function TaskCommits({
  projectId,
  worktreeId,
  checking,
  onOpenChanges,
}: {
  projectId: string;
  worktreeId: string;
  checking: boolean;
  onOpenChanges: () => void;
}) {
  const branch = useQuery(changesQuery(projectId, worktreeId, "branch"));
  const uncommitted = useQuery({ ...changesQuery(projectId, worktreeId, "uncommitted"), enabled: checking });
  const [shown, setShown] = useState<Commit | null>(null);
  const commits = branch.data?.commits ?? [];
  const left = uncommitted.data?.files.length ?? 0;

  if (commits.length === 0 && !checking) return null;
  const unpushed = commits.filter((c) => !c.pushed).length;

  return (
    <section aria-labelledby="commits-heading" className="mt-6 flex flex-col gap-2">
      <div className="flex flex-wrap items-baseline gap-2">
        <h2 id="commits-heading" className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">
          COMMITS
        </h2>
        {commits.length > 0 && (
          <span className="text-[12px] text-subtle">
            {commits.length} on {branch.data?.base_label ? `the branch since ${branch.data.base_label}` : "the branch"}
            {unpushed > 0 && ` · ${unpushed} not pushed`}
          </span>
        )}
      </div>
      {checking && left > 0 && (
        <button
          type="button"
          onClick={onOpenChanges}
          className="flex items-start gap-2 rounded-lg bg-waiting-soft/40 px-3 py-2 text-left text-[12.5px] text-waiting hover:bg-waiting-soft/60"
        >
          <CircleAlert size={14} aria-hidden="true" className="mt-0.5 shrink-0" />
          {left === 1 ? "1 file isn't committed" : `${left} files aren't committed`}: pushing needs everything committed. Show the changes
        </button>
      )}
      {commits.length === 0 ? (
        <p className="text-[13px] text-subtle">No commits on the branch yet.</p>
      ) : (
        <div className="rounded-xl border border-line p-1.5">
          <CommitList commits={commits} onOpen={setShown} />
        </div>
      )}
      <CommitDialog projectId={projectId} worktreeId={worktreeId} commit={shown} onClose={() => setShown(null)} />
    </section>
  );
}

/**
 * Whether the task's branch changes nothing compared to where it started (committed or not): there
 * is nothing to review or to push then. False until known, and for a task without a worktree.
 */
/**
 * Whether moving to a column takes the work on: the last column, or one that commits, pushes or opens
 * a pull request. Approving a plan doesn't: an empty branch is expected then.
 */
export function takesWorkOn(flow: Workflow | undefined, to: string | null | undefined): boolean {
  if (!flow || !to) return false;

  return to === flow.states.at(-1)?.id || flow.nodes.some((n) => n.state === to && (n.type === "commit" || n.type === "push" || n.type === "open_pull_request"));
}

export function useNothingChanged(projectId: string, worktreeId: string | null | undefined, enabled = true): boolean {
  const branch = useQuery({ ...changesQuery(projectId, worktreeId ?? "", "branch"), enabled: enabled && !!worktreeId });

  return !!worktreeId && enabled && branch.isSuccess && branch.data.files.length === 0;
}
