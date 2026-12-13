import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";

import type { StoryEntry, Task } from "../../api";
import { CodeChanges } from "../../asOf";
import { FileDiffView } from "../../components/ChangesView";
import { Button } from "../../components/ui";
import { changesSinceQuery, momentQuery } from "../../queries";
import { entryTime } from "./Story";

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/**
 * The task's code as it was at an entry's moment, from the snapshot of then:
 * the files it had changed, each diff with the entry's line comments as
 * threads, with when their code changed since and in which commit.
 */
export function CodeAt({
  projectId,
  task,
  entry,
  onOpenChanges,
  fallback = null,
}: {
  projectId: string;
  task: Task;
  entry: StoryEntry;
  onOpenChanges: () => void;
  /** What shows when there is no code of then to show. */
  fallback?: ReactNode;
}) {
  const moment = useQuery({ ...momentQuery(task.id, entry.at), enabled: !!task.worktree_id });
  const [picked, setPicked] = useState<string | null>(null);
  // The code then, or what changed from then to now.
  const [mode, setMode] = useState<"then" | "since">("then");
  const snapshotId = moment.data?.snapshot?.id;
  const sinceQuery = useQuery({ ...changesSinceQuery(task.id, snapshotId ?? ""), enabled: mode === "since" && !!snapshotId });
  const worktreeId = task.worktree_id;

  if (!worktreeId) return fallback;

  if (!moment.data) return null;
  const { snapshot, commits_since, changed_since } = moment.data;
  const since = mode === "since" && !!snapshot;
  const files = since ? (sinceQuery.data ?? []) : moment.data.files;
  // The entry's own comments; other moments have none to show.
  const mine = moment.data.comments.filter((c) => entry.refs.comments.includes(c.comment.id));

  if (!snapshot && mine.length === 0) return fallback;

  // When each comment's code changed, and in which commit: its thread shows it.
  const changes = new Map(
    mine.flatMap(({ comment: c, fixed_in }) => (c.code_changed_at === null ? [] : [[c.id, { at: c.code_changed_at, label: `${entryTime(c.code_changed_at)}${fixed_in ? ` in ${fixed_in.short_id}` : ""}` }] as const])),
  );

  const onFile = (path: string) => mine.filter((c) => c.comment.path === path).length;

  const path =
    (picked && files.some((f) => f.path === picked) ? picked : null) ??
    (since ? null : mine.find((c) => files.some((f) => f.path === c.comment.path))?.comment.path) ??
    files[0]?.path ??
    null;

  const index = files.findIndex((f) => f.path === path);
  const file = files[index];

  return (
    <CodeChanges.Provider value={changes}>
    <section aria-label="The code then" className="@container/moment flex flex-col border-b border-line">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line bg-surface/40 px-4 py-2 text-[12.5px] text-muted sm:px-6">
        <span className="min-w-0 flex-1 max-sm:basis-full">
          {since ? (
            <>
              What changed from <span className="font-mono text-fg-2">{entryTime(snapshot.created_at, true)}</span> to now
            </>
          ) : snapshot ? (
            <>
              The code as it was at <span className="font-mono text-fg-2">{entryTime(snapshot.created_at, true)}</span>
              {!changed_since
                ? " · unchanged since"
                : commits_since > 0
                  ? ` · changed since: ${plural(commits_since, "commit", "commits")}`
                  : " · changed since"}
            </>
          ) : (
            "The code of then wasn't kept: this is older than snapshots."
          )}
        </span>
        {snapshot && changed_since && (
          <div role="group" aria-label="Which code" className="flex rounded-lg border border-line-strong p-0.5">
            {(["then", "since"] as const).map((m) => (
              <button
                key={m}
                type="button"
                aria-pressed={mode === m}
                onClick={() => setMode(m)}
                className={clsx(
                  "min-h-7 rounded-md px-2.5 text-[12px] max-sm:min-h-9",
                  mode === m ? "bg-surface-2 text-fg" : "text-subtle hover:text-fg",
                )}
              >
                {m === "then" ? "Then" : "Since then"}
              </button>
            ))}
          </div>
        )}
        <Button variant="ghost" className="!h-8 !px-2 text-[12px]" onClick={onOpenChanges}>
          Show the current code
        </Button>
      </div>
      {since && sinceQuery.error && <p className="px-4 py-3 text-danger sm:px-6">{String(sinceQuery.error.message)}</p>}
      {since && sinceQuery.data?.length === 0 && <p className="px-4 py-3 text-subtle sm:px-6">Nothing changed since.</p>}
      {snapshot && files.length > 0 && (
        <div className="flex min-h-0 @max-3xl/moment:flex-col">
          <ul
            aria-label="Files then"
            className="flex shrink-0 flex-col overflow-auto border-line py-1 @3xl/moment:max-h-[36rem] @3xl/moment:w-60 @3xl/moment:border-r @max-3xl/moment:max-h-48 @max-3xl/moment:border-b"
          >
            {files.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  aria-current={f.path === path ? "true" : undefined}
                  onClick={() => setPicked(f.path)}
                  className={clsx(
                    "flex w-full items-center gap-2 px-3 py-1.5 text-left font-mono text-[12px] hover:bg-surface max-sm:min-h-11",
                    f.path === path ? "bg-surface-2 text-fg" : "text-fg-2",
                  )}
                >
                  <span className="min-w-0 flex-1 truncate" title={f.path}>
                    {f.path}
                  </span>
                  {!since && onFile(f.path) > 0 && (
                    <span className="rounded bg-accent-soft px-1 text-[10.5px] text-[#ffb98a]" title="Comments on it">
                      {onFile(f.path)}
                    </span>
                  )}
                  <span className="text-done">+{f.additions}</span>
                  <span className="text-danger">−{f.deletions}</span>
                </button>
              </li>
            ))}
          </ul>
          {file && (
            <div className="@container/files min-w-0 flex-1 overflow-auto @3xl/moment:max-h-[36rem]">
              <FileDiffView
                key={`${mode}:${snapshot.id}:${file.path}`}
                projectId={projectId}
                worktreeId={worktreeId}
                scope="branch"
                file={file}
                // As they were written: on the lines of then.
                comments={since ? [] : mine.filter((c) => c.comment.path === file.path).map((c) => ({ ...c.comment, code_changed_at: null }))}
                position={{ index, total: files.length }}
                onStep={(d) => setPicked(files[index + d]?.path ?? file.path)}
                fixed={{ snapshot: snapshot.id, task: task.id, since }}
              />
            </div>
          )}
        </div>
      )}
    </section>
    </CodeChanges.Provider>
  );
}
