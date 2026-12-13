import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import {
  ArrowLeft,
  ArrowRight,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsUpDown,
  ChevronUp,
  GitCommitHorizontal,
  MessageCircleQuestion,
  MessageSquarePlus,
  Pencil,
  RotateCcw,
  Send,
  Trash2,
  X,
} from "lucide-react";

import type { AgentSession, Commit, DiffSide, FileChange, ReplyKind, ReviewComment, ReviewReply, ReviewScope } from "../api";
import { parseDiff, type DiffLine, type ParsedDiff } from "../diff";
import { highlightLines } from "../highlight";
import { inRange, rangeLabel, useLineSelection, type LineRange } from "../lineSelection";
import { AskAgent } from "./AskAgent";
import { isLater, useAsOf, useCodeChanges } from "../asOf";
import { Dialog } from "./Dialog";
import { Markdown } from "./Markdown";
import { sessionQuery } from "../auth";
import { harnessAndModel } from "../models";
import { displayName, usersQuery } from "../users";
import {
  changesQuery,
  commentsQuery,
  commitChangesQuery,
  commitDiffQuery,
  keptDiffQuery,
  snapshotDiffQuery,
  diffQuery,
  fileQuery,
  sessionsQuery,
  useAddComment,
  useDeleteComment,
  useEditComment,
  useReplyToComment,
  useResolveComment,
  useSendComments,
} from "../queries";
import { Dropdown } from "./Dropdown";
import { Button, ErrorText, Textarea, ago } from "./ui";

export const kindLabel: Record<FileChange["kind"], { short: string; title: string; color: string }> = {
  added: { short: "A", title: "added", color: "text-done" },
  untracked: { short: "U", title: "new, not added to git", color: "text-done" },
  modified: { short: "M", title: "modified", color: "text-waiting" },
  renamed: { short: "R", title: "renamed", color: "text-accent" },
  deleted: { short: "D", title: "deleted", color: "text-danger" },
  type_changed: { short: "T", title: "type changed", color: "text-waiting" },
};

/**
 * A worktree's changes for review: changed files, their diffs with inline
 * comments, and sending the comments to an agent as one prompt.
 */
export function ChangesView({
  projectId,
  worktreeId,
  sessionId,
  initialPath,
  className,
  main,
}: {
  projectId: string;
  worktreeId: string;
  /** The project's own checkout: nothing is "since" its branch, only uncommitted work. */
  main?: boolean;
  /** Preferred session to send comments to. */
  sessionId?: string;
  /** The file to show first, e.g. from "Show diff" in the file browser. */
  initialPath?: string;
  className?: string;
}) {
  const [scope, setScope] = useState<ReviewScope>(main ? "uncommitted" : "branch");
  const changes = useQuery(changesQuery(projectId, worktreeId, scope));
  const comments = useQuery(commentsQuery(projectId, worktreeId));
  // The base's name stays shown while looking at uncommitted work.
  const branch = useQuery({ ...changesQuery(projectId, worktreeId, "branch"), enabled: scope === "branch" && !main });
  const [selected, setSelected] = useState<string | null>(initialPath ?? null);
  // Phones show the file list or one diff.
  const [phoneDiff, setPhoneDiff] = useState(false);

  const files = changes.data?.files ?? [];
  const file = files.find((f) => f.path === selected) ?? files[0];

  const byFile = useMemo(() => {
    const m = new Map<string, ReviewComment[]>();

    for (const c of comments.data ?? []) m.set(c.path, [...(m.get(c.path) ?? []), c]);

    return m;
  }, [comments.data]);

  // Your drafts: a reviewer agent's go back with its review, someone else's are theirs to send.
  const me = useQuery(sessionQuery).data?.user.id;
  const drafts = (comments.data ?? []).filter((c) => !c.sent_at && !c.author_session_id && c.author_id === me);
  // Threads someone still has to deal with: sent ones and the reviewer's.
  const open = (comments.data ?? []).filter((c) => isThread(c) && c.resolved_at === null).length;
  const added = files.reduce((n, f) => n + f.additions, 0);
  const removed = files.reduce((n, f) => n + f.deletions, 0);

  return (
    <div className={clsx("@container/files flex min-h-0 flex-col", className)}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-2 sm:px-4">
        {main ? (
          <p className="text-[12px] text-fg-2">Uncommitted</p>
        ) : (
        <div role="group" aria-label="Compare" className="flex rounded-lg border border-line-strong p-0.5 text-[12px]">
          {(["branch", "uncommitted"] as const).map((s) => (
            <button
              key={s}
              type="button"
              aria-pressed={scope === s}
              onClick={() => setScope(s)}
              className={clsx(
                "min-h-8 rounded-md px-2.5 max-sm:min-h-10",
                scope === s ? "bg-surface-2 text-fg" : "text-muted hover:text-fg",
              )}
            >
              {s === "branch" ? `Since ${branch.data?.base_label ?? "base"}` : "Uncommitted"}
            </button>
          ))}
        </div>
        )}
        {changes.data && (
          <p className="text-[12px] text-subtle">
            {files.length} {files.length === 1 ? "file" : "files"}
            {files.length > 0 && (
              <>
                {" · "}
                <span className="text-done">+{added}</span> <span className="text-danger">−{removed}</span>
              </>
            )}
          </p>
        )}
        {open > 0 && (
          <p className="text-[12px] text-waiting">
            {open} open {open === 1 ? "thread" : "threads"}
          </p>
        )}
        <SendBar projectId={projectId} worktreeId={worktreeId} drafts={drafts.length} preferred={sessionId} />
      </div>
      <ErrorText error={changes.error} />

      {changes.isPending ? (
        <p className="p-6 text-center text-subtle">Loading…</p>
      ) : changes.data && files.length === 0 ? (
        <div className="flex flex-1 flex-col gap-4 overflow-auto p-6">
          <p className="text-center text-subtle">
            {scope === "branch" ? `No changes since ${changes.data.base_label}.` : "Nothing uncommitted."}
          </p>
          <Commits projectId={projectId} worktreeId={worktreeId} commits={changes.data.commits} />
        </div>
      ) : (
        <div className="flex min-h-0 flex-1">
          <nav
            aria-label="Changed files"
            className={clsx(
              "flex shrink-0 flex-col overflow-auto border-line @3xl/files:w-72 @3xl/files:border-r",
              phoneDiff ? "@max-3xl/files:hidden" : "@max-3xl/files:flex-1",
            )}
          >
            <ul className="flex flex-col p-1.5">
              {files.map((f) => {
                const k = kindLabel[f.kind];
                const n = byFile.get(f.path)?.length ?? 0;
                const slash = f.path.lastIndexOf("/");

                return (
                  <li key={f.path}>
                    <button
                      type="button"
                      aria-current={f.path === file?.path ? "true" : undefined}
                      onClick={() => {
                        setSelected(f.path);
                        setPhoneDiff(true);
                      }}
                      className={clsx(
                        "flex w-full min-h-8 items-center gap-2 rounded-md px-2 text-left text-[12.5px] max-md:min-h-11",
                        f.path === file?.path ? "@3xl/files:bg-surface-2 @3xl/files:text-fg" : "text-fg-2 hover:bg-surface",
                      )}
                    >
                      <span title={k.title} className={clsx("w-3 shrink-0 font-mono text-[11px] font-semibold", k.color)}>
                        {k.short}
                      </span>
                      <span className="min-w-0 flex-1 truncate font-mono" title={f.path}>
                        {slash >= 0 && <span className="text-subtle">{f.path.slice(0, slash + 1)}</span>}
                        {f.path.slice(slash + 1)}
                      </span>
                      {n > 0 && (
                        <span className="flex shrink-0 items-center gap-0.5 text-[11px] text-waiting" title={`${n} comments`}>
                          <MessageSquarePlus size={11} aria-hidden="true" />
                          {n}
                        </span>
                      )}
                      <span className="shrink-0 font-mono text-[11px]">
                        {f.binary ? (
                          <span className="text-subtle">bin</span>
                        ) : (
                          <>
                            <span className="text-done">+{f.additions}</span> <span className="text-danger">−{f.deletions}</span>
                          </>
                        )}
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
            {/* Narrow, the list stands alone until a file is picked. And how to comment, which a diff doesn't show until a line is picked. */}
            <p className="px-3.5 pb-3 text-[12.5px] text-subtle @3xl/files:hidden">Pick a file to see its changes, then a line number to comment on it.</p>
            <p className="px-3.5 pb-3 text-[12.5px] text-subtle @max-3xl/files:hidden">Pick a line number to comment on it.</p>
            {changes.data && changes.data.commits.length > 0 && (
              <div className="mt-auto border-t border-line p-1.5">
                <Commits projectId={projectId} worktreeId={worktreeId} commits={changes.data.commits} />
              </div>
            )}
          </nav>
          <section className={clsx("min-w-0 flex-1 flex-col overflow-auto", phoneDiff ? "flex" : "@max-3xl/files:hidden @3xl/files:flex")}>
            {file && (
              <FileDiffView
                key={`${scope}:${file.path}`}
                projectId={projectId}
                worktreeId={worktreeId}
                scope={scope}
                file={file}
                comments={byFile.get(file.path) ?? []}
                onBack={() => setPhoneDiff(false)}
                position={{ index: files.indexOf(file), total: files.length }}
                onStep={(d) => setSelected(files[files.indexOf(file) + d]?.path ?? file.path)}
              />
            )}
          </section>
        </div>
      )}
    </div>
  );
}

function Commits({ projectId, worktreeId, commits }: { projectId: string; worktreeId: string; commits: Commit[] }) {
  const [open, setOpen] = useState(false);
  const [shown, setShown] = useState<Commit | null>(null);

  if (commits.length === 0) return null;

  return (
    <div className="flex flex-col">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex min-h-8 items-center gap-1.5 rounded-md px-2 text-[12px] text-muted hover:bg-surface hover:text-fg max-md:min-h-11"
      >
        {open ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}
        {commits.length} {commits.length === 1 ? "commit" : "commits"} on this branch
      </button>
      {open && <CommitList commits={commits} onOpen={setShown} compact />}
      <CommitDialog projectId={projectId} worktreeId={worktreeId} commit={shown} onClose={() => setShown(null)} />
    </div>
  );
}

/** A branch's commits, newest first; each opens its diff. */
export function CommitList({ commits, onOpen, compact }: { commits: Commit[]; onOpen: (c: Commit) => void; compact?: boolean }) {
  return (
    <ol className={clsx("flex flex-col", compact ? "gap-0.5 px-1 pb-1" : "gap-1")} aria-label="Commits">
      {commits.map((c) => (
        <li key={c.id}>
          <button
            type="button"
            onClick={() => onOpen(c)}
            className="flex w-full min-h-10 items-start gap-2 rounded-md px-1.5 py-1 text-left text-[12px] hover:bg-surface-2/60 max-md:min-h-11"
          >
            <GitCommitHorizontal size={13} className="mt-0.5 shrink-0 text-subtle" aria-hidden="true" />
            <span className="min-w-0 flex-1">
              <span className={clsx("block text-fg-2", compact ? "truncate" : "text-[13px]")} title={c.summary}>
                {c.summary}
              </span>
              <span className="block text-[11px] text-subtle">
                <span className="font-mono">{c.short_id}</span> · {c.author} · {ago(c.time)}
              </span>
            </span>
            <span
              className={clsx(
                "shrink-0 rounded-full px-1.5 text-[10.5px]",
                c.pushed ? "bg-surface-2 text-subtle" : "bg-waiting-soft text-waiting",
              )}
            >
              {c.pushed ? "pushed" : "not pushed"}
            </span>
          </button>
        </li>
      ))}
    </ol>
  );
}

/** One commit in a dialog: its message, the files it changed and their diffs. */
export function CommitDialog({
  projectId,
  worktreeId,
  commit,
  onClose,
}: {
  projectId: string;
  worktreeId: string;
  commit: Commit | null;
  onClose: () => void;
}) {
  return (
    <Dialog open={commit !== null} onClose={onClose} title={commit ? `Commit ${commit.short_id}` : "Commit"} huge>
      {commit && <CommitView projectId={projectId} worktreeId={worktreeId} commit={commit} />}
    </Dialog>
  );
}

export function CommitView({ projectId, worktreeId, commit }: { projectId: string; worktreeId: string; commit: Commit }) {
  const files = useQuery(commitChangesQuery(projectId, worktreeId, commit.id));
  const list = files.data ?? [];
  const [selected, setSelected] = useState<string | null>(null);
  const file = list.find((f) => f.path === selected) ?? list[0];

  return (
    <div className="@container/files flex min-h-0 flex-col">
      <div className="border-b border-line px-5 py-3">
        <p className="text-[14px] font-medium text-fg">{commit.summary}</p>
        {commit.body && <pre className="mt-1.5 font-sans text-[13px] whitespace-pre-wrap text-fg-2">{commit.body}</pre>}
        <p className="mt-1.5 text-[11.5px] text-subtle">
          <span className="font-mono">{commit.short_id}</span> · {commit.author} · {ago(commit.time)} · {commit.pushed ? "pushed" : "not pushed yet"}
        </p>
      </div>
      <ErrorText error={files.error} />
      {files.isPending && <p className="p-6 text-center text-subtle">Loading…</p>}
      {list.length > 0 && (
        <div className="flex min-h-0 flex-col @3xl/files:flex-row">
          <ul
            aria-label="Files in the commit"
            className="flex shrink-0 flex-col border-line p-1.5 @max-3xl/files:max-h-40 @max-3xl/files:overflow-auto @max-3xl/files:border-b @3xl/files:w-64 @3xl/files:border-r"
          >
            {list.map((f) => {
              const k = kindLabel[f.kind];

              return (
                <li key={f.path}>
                  <button
                    type="button"
                    aria-current={f.path === file?.path ? "true" : undefined}
                    onClick={() => setSelected(f.path)}
                    className={clsx(
                      "flex w-full min-h-8 items-center gap-2 rounded-md px-2 text-left text-[12px] max-md:min-h-10",
                      f.path === file?.path ? "bg-surface-2 text-fg" : "text-fg-2 hover:bg-surface",
                    )}
                  >
                    <span title={k.title} className={clsx("w-3 shrink-0 font-mono text-[11px] font-semibold", k.color)}>
                      {k.short}
                    </span>
                    <span className="min-w-0 flex-1 truncate font-mono" title={f.path}>
                      {f.path}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
          <section className="min-w-0 flex-1">
            {file && (
              <FileDiffView
                key={file.path}
                projectId={projectId}
                worktreeId={worktreeId}
                scope="branch"
                file={file}
                comments={[]}
                position={{ index: list.indexOf(file), total: list.length }}
                onStep={(d) => setSelected(list[list.indexOf(file) + d]?.path ?? file.path)}
                fixed={{ commit: commit.id }}
              />
            )}
          </section>
        </div>
      )}
    </div>
  );
}

/**
 * A comment's file as it was when the comment was written, at the commented
 * lines; or, for comments from before diffs were kept, a way to the current code.
 */
export function KeptDiffView({
  projectId,
  worktreeId,
  comment,
  onShowCurrent,
}: {
  projectId: string;
  worktreeId: string;
  comment: ReviewComment;
  onShowCurrent: () => void;
}) {
  const kept = useQuery(keptDiffQuery(projectId, worktreeId, comment.id));
  const file: FileChange = { path: comment.path, old_path: null, kind: "modified", additions: 0, deletions: 0, binary: false };

  const showCurrent = (
    <Button variant="ghost" className="!h-8 !px-2 text-[12px]" onClick={onShowCurrent}>
      Show the current code
    </Button>
  );

  if (kept.isPending) return <p className="p-6 text-center text-subtle">Loading…</p>;

  if (!kept.data)
    return (
      <div className="flex flex-col items-center gap-2 p-6 text-center">
        <p className="text-subtle">The code wasn't kept for this comment: it's older than this feature.</p>
        {showCurrent}
      </div>
    );
  const { diff, line, end_line } = kept.data;
  const highlight: LineRange = { side: comment.side, from: line, to: end_line ?? line };

  return (
    <div className="@container/files flex min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-surface/40 px-4 py-2 text-[12.5px] text-muted">
        <span className="min-w-0 flex-1">The code as it was when the comment was written.</span>
        {showCurrent}
      </div>
      <FileDiffView
        projectId={projectId}
        worktreeId={worktreeId}
        scope="branch"
        file={file}
        comments={[{ ...comment, line, end_line, code_changed_at: null }]}
        position={{ index: 0, total: 1 }}
        onStep={() => {}}
        fixed={{ kept: diff, highlight }}
      />
    </div>
  );
}

/** A run of unchanged lines the diff leaves out, between two hunks (or at either end). */
interface Gap {
  index: number;
  /** New-side lines `from..=to`; old-side numbers are `new + delta`. */
  from: number;
  to: number;
  delta: number;
  header?: string;
}

type Item = { type: "line"; line: DiffLine } | { type: "gap"; gap: Gap; hidden: number };

const EXPAND_STEP = 20;

/** Whether a comment or selection ending on `side`/`end` ends on this line. */
const endsOn = (side: DiffSide, end: number, l: DiffLine) =>
  side === "old" ? l.kind !== "add" && l.old === end : l.kind !== "del" && l.new === end;

/**
 * What a read-only diff shows instead of the worktree's: one commit, or a
 * diff kept from earlier (with the lines to point at).
 */
export type FixedDiff =
  | { commit: string }
  | { kept: string; highlight: LineRange }
  /** A snapshot of a task's worktree, against the task's base then; or with `since`, from it to now. */
  | { snapshot: string; task: string; since?: boolean };

const noSelect = () => ({ disabled: true });

export function FileDiffView({
  projectId,
  worktreeId,
  scope,
  file,
  comments: given,
  onBack,
  position,
  onStep,
  fixed,
}: {
  projectId: string;
  worktreeId: string;
  scope: ReviewScope;
  file: FileChange;
  comments: ReviewComment[];
  onBack?: () => void;
  /** Where the file is in the list, for previous/next on phones. */
  position: { index: number; total: number };
  onStep: (delta: -1 | 1) => void;
  /** Read-only: no comments or questions on it. */
  fixed?: FixedDiff;
}) {
  const commit = fixed && "commit" in fixed ? fixed.commit : null;
  const kept = fixed && "kept" in fixed ? fixed : null;
  const live = useQuery({ ...diffQuery(projectId, worktreeId, scope, file), enabled: !fixed });
  const committed = useQuery({ ...commitDiffQuery(projectId, worktreeId, commit ?? "", file), enabled: commit !== null });
  const snapshot = fixed && "snapshot" in fixed ? fixed : null;

  const snapped = useQuery({
    ...snapshotDiffQuery(snapshot?.task ?? "", snapshot?.snapshot ?? "", file, !!snapshot?.since),
    enabled: snapshot !== null,
  });

  const diff = kept
    ? { data: { diff: kept.kept, truncated: false }, error: null, isPending: false }
    : commit !== null
      ? committed
      : snapshot
        ? snapped
        : live;

  // The file as it is now: highlighting with full context, and the lines between hunks.
  const current = useQuery({
    ...fileQuery(projectId, worktreeId, file.path),
    enabled: !fixed && file.kind !== "deleted" && !file.binary,
  });

  const [split, setSplit] = useSplitDiff();
  const parsed = useMemo(() => (diff.data ? parseDiff(diff.data.diff) : null), [diff.data]);

  const fileLines = useMemo(() => {
    const content = current.data?.content;

    if (content == null || !parsed) return null;
    const lines = content.replace(/\n$/, "").split("\n");
    // Only when it matches the diff (the file may have changed since).
    const matches = parsed.hunks.every((h) => h.lines.every((l) => l.kind === "del" || lines[l.new - 1] === l.text));

    return matches ? lines : null;
  }, [current.data, parsed]);

  const colors = useDiffHighlight(file.path, parsed, fileLines);
  const [expanded, setExpanded] = useState<Record<number, { down: number; up: number }>>({});
  const selection = useLineSelection();
  const range = kept ? kept.highlight : fixed ? null : selection.range;
  const [action, setAction] = useState<{ kind: "comment" | "ask"; range: LineRange } | null>(null);
  // The comment whose card the pointer is on.
  const [hot, setHot] = useState<string | null>(null);

  const items = useMemo(() => {
    const out: Item[] = [];

    if (!parsed) return out;
    const hunks = parsed.hunks;
    const context = (n: number, delta: number) => out.push({ type: "line", line: { kind: "context", old: n + delta, new: n, text: fileLines![n - 1]! } });

    for (let i = 0; i <= hunks.length; i++) {
      const next = hunks[i];
      const prev = hunks[i - 1];

      if (!next && !prev) break;

      const gap: Gap = {
        index: i,
        from: prev ? prev.newEnd : 1,
        to: next ? next.newStart - 1 : (fileLines?.length ?? 0),
        delta: next ? next.oldStart - next.newStart : prev!.oldEnd - prev!.newEnd,
        header: next?.header,
      };

      const total = fileLines ? Math.max(0, gap.to - gap.from + 1) : 0;
      const e = expanded[i] ?? { down: 0, up: 0 };
      const down = Math.min(e.down, total);
      const up = Math.min(e.up, total - down);

      for (let n = gap.from; n < gap.from + down; n++) context(n, gap.delta);
      const hidden = total - down - up;

      // Once a gap is fully shown its hunk header goes, unless nothing could
      // be shown (the file's text is unknown, or the hunk starts the file).
      if (hidden > 0 || (next && (!fileLines || (i === 0 && total === 0)))) out.push({ type: "gap", gap, hidden });

      for (let n = gap.to - up + 1; n <= gap.to; n++) context(n, gap.delta);

      if (next) for (const line of next.lines) out.push({ type: "line", line });
    }

    return out;
  }, [parsed, fileLines, expanded]);

  const shownLines = items.flatMap((it) => (it.type === "line" ? [it.line] : []));
  // The code of then shows a comment where its lines were then: it may have moved with the code since.
  const comments = fixed ? given.map((c) => anchoredThen(c, shownLines)) : given;

  const expand = (gap: Gap, hidden: number, dir: "down" | "up" | "all") =>
    setExpanded((x) => {
      const e = x[gap.index] ?? { down: 0, up: 0 };
      const step = dir === "all" ? hidden : EXPAND_STEP;

      return { ...x, [gap.index]: dir === "up" ? { ...e, up: e.up + step } : { ...e, down: e.down + step } };
    });

  /** The text of a range's lines, from the file when it is the current side. */
  const rangeText = (r: LineRange) => {
    if (r.side === "new" && fileLines) return fileLines.slice(r.from - 1, r.to).join("\n");

    return shownLines
      .filter((l) => (r.side === "old" ? l.kind !== "add" && inRange(r, "old", l.old) : l.kind !== "del" && inRange(r, "new", l.new)))
      .map((l) => l.text)
      .join("\n");
  };

  const placed = (side: DiffSide, end: number) => shownLines.some((l) => endsOn(side, end, l));
  // Comments whose code changed stay with the code as it was, not on whatever line has their number now.
  const outdated = comments.filter((c) => c.code_changed_at !== null || !placed(c.side, c.end_line ?? c.line));

  const closeAction = () => {
    setAction(null);
    selection.clear();
  };

  /** Comments, the selection's actions or the open composer that end on these lines, as a full-width row. */
  const extraRow = (lines: DiffLine[], colSpan: number) => {
    const ending = (r: { side: DiffSide; to: number }) => lines.some((l) => endsOn(r.side, r.to, l));
    const here = comments.filter((c) => c.code_changed_at === null && ending({ side: c.side, to: c.end_line ?? c.line }));
    const open = action && ending(action.range) ? action : null;
    const bar = !fixed && !action && range && ending(range) ? range : null;

    if (here.length === 0 && !open && !bar) return null;

    return (
      <tr>
        <td colSpan={colSpan} className="border-y border-line bg-surface/50 py-2 font-sans">
          <div className="sticky left-3 flex w-[min(48rem,calc(100cqw-1.5rem))] flex-col gap-2 px-3">
            {here.map((c) => (
              // Pointing at a comment tints the lines it is on.
              <div key={c.id} onMouseEnter={() => setHot(c.id)} onMouseLeave={() => setHot((h) => (h === c.id ? null : h))}>
                <CommentCard projectId={projectId} worktreeId={worktreeId} comment={c} readOnly={!!fixed} />
              </div>
            ))}
            {bar && (
              <SelectionBar
                range={bar}
                onComment={() => setAction({ kind: "comment", range: bar })}
                onAsk={() => setAction({ kind: "ask", range: bar })}
                onClear={selection.clear}
              />
            )}
            {open?.kind === "comment" && (
              <CommentComposer
                projectId={projectId}
                worktreeId={worktreeId}
                path={file.path}
                range={open.range}
                text={rangeText(open.range)}
                onDone={closeAction}
              />
            )}
            {open?.kind === "ask" && (
              <AskAgent
                projectId={projectId}
                worktreeId={worktreeId}
                path={file.path}
                range={open.range}
                code={rangeText(open.range)}
                onClose={closeAction}
              />
            )}
          </div>
        </td>
      </tr>
    );
  };

  // Rows between two gaps, as single lines or side-by-side pairs.
  const segments: ({ type: "gap"; gap: Gap; hidden: number } | { type: "lines"; lines: DiffLine[] })[] = [];

  for (const it of items) {
    const last = segments[segments.length - 1];

    if (it.type === "gap") segments.push(it);
    else if (last?.type === "lines") last.lines.push(it.line);
    else segments.push({ type: "lines", lines: [it.line] });
  }

  const colSpan = split ? 4 : 3;

  // The lines each comment still on its code covers.
  const marks: CommentMark[] = comments
    .filter((c) => c.code_changed_at === null && c.resolved_at === null && placed(c.side, c.end_line ?? c.line))
    .map((c) => ({ side: c.side, from: c.line, to: c.end_line ?? c.line, draft: c.sent_at === null, hot: c.id === hot }));

  const lineProps = { colors, range, marks, numberProps: fixed ? noSelect : selection.handlers };
  // A kept diff opens at the commented lines.
  const table = useRef<HTMLDivElement>(null);
  const hasLines = items.length > 0;
  useEffect(() => {
    if (kept && hasLines) table.current?.querySelector("[data-selected]")?.scrollIntoView({ block: "center" });
  }, [kept, hasLines]);

  return (
    <div className="@container/diff flex min-w-0 flex-col">
      <div className="sticky top-0 z-10 flex items-center gap-2 border-b border-line bg-bg px-3 py-2">
        {onBack && (
          <button
            type="button"
            onClick={onBack}
            aria-label="Back to the files"
            className="flex size-9 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-surface-2 @3xl/files:hidden"
          >
            <ArrowLeft size={17} aria-hidden="true" />
          </button>
        )}
        <div className="min-w-0 flex-1">
          <p className="truncate font-mono text-[12.5px] text-fg" title={file.path}>
            {file.old_path && <span className="text-subtle">{file.old_path} → </span>}
            {file.path}
          </p>
          <p className="font-mono text-[11px] text-subtle @3xl/files:hidden">
            {position.index + 1} of {position.total} files · <span className="text-done">+{file.additions}</span>{" "}
            <span className="text-danger">−{file.deletions}</span>
          </p>
        </div>
        <span className="shrink-0 text-[12px] text-subtle @max-xl/diff:hidden">{kindLabel[file.kind].title}</span>
        <div role="group" aria-label="Diff layout" className="flex rounded-lg border border-line-strong p-0.5 text-[12px] @max-md/diff:hidden">
          {([false, true] as const).map((v) => (
            <button
              key={String(v)}
              type="button"
              aria-pressed={split === v}
              onClick={() => setSplit(v)}
              className={clsx("min-h-7 rounded-md px-2.5", split === v ? "bg-surface-2 text-fg" : "text-muted hover:text-fg")}
            >
              {v ? "Split" : "Unified"}
            </button>
          ))}
        </div>
        <div className={clsx("flex @3xl/files:hidden", position.total < 2 && "hidden")}>
          <button
            type="button"
            aria-label="Previous file"
            disabled={position.index <= 0}
            onClick={() => onStep(-1)}
            className="flex size-10 items-center justify-center rounded-lg text-muted hover:bg-surface-2 disabled:opacity-30"
          >
            <ArrowLeft size={17} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label="Next file"
            disabled={position.index >= position.total - 1}
            onClick={() => onStep(1)}
            className="flex size-10 items-center justify-center rounded-lg text-muted hover:bg-surface-2 disabled:opacity-30"
          >
            <ArrowRight size={17} aria-hidden="true" />
          </button>
        </div>
      </div>
      <ErrorText error={diff.error} />
      {diff.isPending && <p className="p-6 text-center text-subtle">Loading…</p>}
      {parsed?.notes.map((n) => (
        <p key={n} className="px-4 pt-2 font-mono text-[12px] text-subtle">
          {n}
        </p>
      ))}
      {diff.data?.truncated && <p className="px-4 pt-2 text-[12px] text-waiting">The diff is too long and was cut off.</p>}
      {outdated.length > 0 && (
        // Folded when there are several, so the diff stays in view.
        <details open={outdated.length < 2} className="group m-3 rounded-lg border border-line p-2.5">
          <summary className="cursor-pointer text-[12px] text-subtle">
            {outdated.length} {outdated.length === 1 ? "comment" : "comments"} on code that changed since, or on lines not shown in the diff
          </summary>
          <div className="mt-2 flex flex-col gap-2">
            {outdated.map((c) => (
              <CommentCard key={c.id} projectId={projectId} worktreeId={worktreeId} comment={c} showLine />
            ))}
          </div>
        </details>
      )}
      {parsed && parsed.binary && <p className="p-6 text-center text-subtle">Binary file, no diff to show.</p>}
      {parsed && !parsed.binary && parsed.hunks.length === 0 && (
        <p className="p-6 text-center text-subtle">No content changes (only renamed or mode changed).</p>
      )}
      {parsed && parsed.hunks.length > 0 && (
        <div ref={table} className="overflow-x-auto pb-6 font-mono text-[12.5px] leading-[1.55]">
          <table className={clsx("w-full border-collapse", split && "table-fixed")}>
            {split && (
              // Fixed widths; the gap rows span all columns and would set none.
              // One per cell of a split row: number and code, old then new.
              <colgroup>
                <col className="w-12" />
                <col />
                <col className="w-12" />
                <col />
              </colgroup>
            )}
            <tbody className="hljs">
              {segments.map((seg, si) =>
                seg.type === "gap" ? (
                  <GapRow key={`g${seg.gap.index}`} gap={seg.gap} hidden={seg.hidden} last={!seg.gap.header} colSpan={colSpan} onExpand={(d) => expand(seg.gap, seg.hidden, d)} />
                ) : split ? (
                  pairLines(seg.lines).map((pair, pi) => (
                    <RowGroup key={`${si}:${pi}`}>
                      <SplitRow pair={pair} {...lineProps} />
                      {extraRow([pair.left, pair.right].filter((l): l is DiffLine => !!l), colSpan)}
                    </RowGroup>
                  ))
                ) : (
                  seg.lines.map((line, li) => (
                    <RowGroup key={`${si}:${li}`}>
                      <LineRow line={line} {...lineProps} />
                      {extraRow([line], colSpan)}
                    </RowGroup>
                  ))
                ),
              )}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

/**
 * Syntax colours per line: the current file highlighted as a whole when it
 * matches the diff (so multi-line strings and comments come out right), else
 * each hunk's side on its own. Removed lines come from each hunk's old side.
 */
function useDiffHighlight(path: string, parsed: ParsedDiff | null, fileLines: string[] | null) {
  const [colors, setColors] = useState<LineColors | null>(null);
  useEffect(() => {
    setColors(null);

    if (!parsed || parsed.hunks.length === 0) return;
    let live = true;
    void (async () => {
      const old = new Map<number, string>();
      const now = new Map<number, string>();

      const fill = async (into: Map<number, string>, numbered: { n: number; text: string }[]) => {
        const html = await highlightLines(numbered.map((x) => x.text).join("\n"), path);

        if (html) numbered.forEach((x, i) => into.set(x.n, html[i] ?? ""));

        return html !== null;
      };

      for (const h of parsed.hunks) {
        const before = h.lines.flatMap((l) => (l.kind === "add" ? [] : [{ n: l.old, text: l.text }]));

        if (!(await fill(old, before))) return; // not a language we colour

        if (!fileLines) await fill(now, h.lines.flatMap((l) => (l.kind === "del" ? [] : [{ n: l.new, text: l.text }])));
      }

      if (fileLines) await fill(now, fileLines.map((text, i) => ({ n: i + 1, text })));

      if (live) setColors({ old, new: now });
    })();

    return () => {
      live = false;
    };
  }, [path, parsed, fileLines]);

  return colors;
}

type LineColors = { old: Map<number, string>; new: Map<number, string> };

function GapRow({
  gap,
  hidden,
  last,
  colSpan,
  onExpand,
}: {
  gap: Gap;
  hidden: number;
  /** After the last hunk: only expands downwards. */
  last: boolean;
  colSpan: number;
  onExpand: (dir: "down" | "up" | "all") => void;
}) {
  const button = (dir: "down" | "up" | "all", label: string, Icon: typeof ChevronUp) => (
    <button
      type="button"
      onClick={() => onExpand(dir)}
      aria-label={label}
      title={label}
      className="flex h-6 w-full items-center justify-center text-[#7aa7c7] hover:bg-[#25384a] hover:text-fg max-md:h-9"
    >
      <Icon size={14} aria-hidden="true" />
    </button>
  );

  const first = gap.index === 0;

  return (
    <tr className="bg-[#161d26]">
      <td colSpan={colSpan === 4 ? 1 : 2} className="p-0 align-middle">
        {hidden > 0 && (
          <div className="flex flex-col">
            {hidden <= EXPAND_STEP
              ? button("all", `Show ${hidden} hidden ${hidden === 1 ? "line" : "lines"}`, ChevronsUpDown)
              : (
                  <>
                    {!first && button("down", `Show ${EXPAND_STEP} more lines below`, ChevronDown)}
                    {!last && button("up", `Show ${EXPAND_STEP} more lines above`, ChevronUp)}
                  </>
                )}
          </div>
        )}
      </td>
      <td colSpan={colSpan === 4 ? 3 : 1} className="px-3 py-1 text-[11.5px] text-[#7aa7c7]">
        {gap.header ?? (hidden > 0 ? `${hidden} more ${hidden === 1 ? "line" : "lines"}` : "")}
      </td>
    </tr>
  );
}

/** The diff layout, remembered on this device. */
function useSplitDiff(): [boolean, (v: boolean) => void] {
  const [split, setSplit] = useState(() => {
    try {
      return localStorage.getItem("stithy.diff.split") === "1";
    } catch {
      return false;
    }
  });

  const set = (v: boolean) => {
    setSplit(v);

    try {
      localStorage.setItem("stithy.diff.split", v ? "1" : "0");
    } catch {
      // Not remembered then.
    }
  };

  return [split, set];
}

/**
 * Lines side by side: context on both sides, a run of removals next to the
 * additions that follow it.
 */
function pairLines(lines: DiffLine[]): { left?: DiffLine; right?: DiffLine }[] {
  const out: { left?: DiffLine; right?: DiffLine }[] = [];
  let i = 0;

  while (i < lines.length) {
    const l = lines[i]!;

    if (l.kind === "context") {
      out.push({ left: l, right: l });
      i++;
      continue;
    }

    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];

    while (i < lines.length && lines[i]!.kind === "del") dels.push(lines[i++]!);

    while (i < lines.length && lines[i]!.kind === "add") adds.push(lines[i++]!);

    for (let k = 0; k < Math.max(dels.length, adds.length); k++) out.push({ left: dels[k], right: adds[k] });
  }

  return out;
}

interface LineProps {
  colors: LineColors | null;
  range: LineRange | null;
  /** The lines comments are on, marked at their left edge; `hot` is the one whose card the pointer is on. */
  marks: CommentMark[];
  /** A read-only diff's numbers are disabled. */
  numberProps: (side: DiffSide, line: number) => Partial<ReturnType<ReturnType<typeof useLineSelection>["handlers"]>> & { disabled?: boolean };
}

const selectedBg = "bg-[#3a2a12]";
const hotBg = "bg-[#2e2410]";

interface CommentMark extends LineRange {
  draft: boolean;
  hot: boolean;
}

/** How a line shows the comments on it: a bar at its left edge (a draft's in amber), tinted while its card is pointed at. */
function markOf(marks: CommentMark[], line: DiffLine | undefined, which?: DiffSide) {
  // A context line has both numbers: a comment on either side is on it (in a split diff, on the side shown).
  const old = line && line.kind !== "add" && which !== "new" ? line.old : undefined;
  const now = line && line.kind !== "del" && which !== "old" ? line.new : undefined;
  const on = marks.filter((m) => inRange(m, "old", old) || inRange(m, "new", now));

  if (on.length === 0) return { bar: "", tint: false };

  return { bar: on.some((m) => m.draft) ? "shadow-[inset_3px_0_0_var(--color-waiting)]" : "shadow-[inset_3px_0_0_var(--color-subtle)]", tint: on.some((m) => m.hot) };
}

/** A line number that selects the line (shift-click or drag for a range). */
function LineNumber({ side, n, numberProps, className }: { side: DiffSide; n: number; numberProps: LineProps["numberProps"]; className?: string }) {
  return (
    <td className={clsx("pr-2 text-right align-top select-none", className)}>
      <button
        type="button"
        {...numberProps(side, n)}
        aria-label={`Select ${side === "old" ? "old " : ""}line ${n}`}
        // On touch the target reaches sideways into the gutter; rows stay their height.
        className="relative w-full cursor-pointer text-right text-subtle pointer-coarse:before:absolute pointer-coarse:before:-inset-x-3 pointer-coarse:before:-inset-y-px hover:text-fg disabled:cursor-default disabled:hover:text-subtle aria-pressed:font-semibold aria-pressed:text-accent"
      >
        {n}
      </button>
    </td>
  );
}

/** The line's code, coloured when the language is known. */
function Code({ line, colors }: { line: DiffLine; colors: LineColors | null }) {
  const html = line.kind === "del" ? colors?.old.get(line.old) : colors?.new.get(line.new);

  // highlight.js escapes the code; only its own spans are markup.
  return html !== undefined ? <span dangerouslySetInnerHTML={{ __html: html }} /> : <>{line.text}</>;
}

function SplitRow({ pair, colors, range, marks, numberProps }: { pair: { left?: DiffLine; right?: DiffLine } } & LineProps) {
  const side = (l: DiffLine | undefined, which: "old" | "new") => {
    const changed = l && l.kind !== "context";
    const n = !l ? undefined : which === "old" ? (l.kind !== "add" ? l.old : undefined) : l.kind !== "del" ? l.new : undefined;
    const selected = inRange(range, which, n);
    const mark = markOf(marks, l, which);
    const bg = selected ? selectedBg : mark.tint ? hotBg : !l ? "bg-[#161410]" : changed ? (which === "old" ? "bg-[#2e1517]" : "bg-[#13291c]") : "";

    return (
      <>
        {n !== undefined ? (
          <LineNumber side={which} n={n} numberProps={numberProps} className={clsx("w-12 pl-2", bg, mark.bar)} />
        ) : (
          <td className={clsx("w-12", bg)} />
        )}
        <td
          data-selected={selected || undefined}
          className={clsx("overflow-hidden pr-3 align-top text-ellipsis whitespace-pre text-fg-2", bg, which === "old" && "border-r border-line")}
        >
          {l && <Code line={l} colors={colors} />}
        </td>
      </>
    );
  };

  return (
    <tr className="group">
      {side(pair.left, "old")}
      {side(pair.right, "new")}
    </tr>
  );
}

const RowGroup = ({ children }: { children: React.ReactNode }) => <>{children}</>;

function LineRow({ line, colors, range, marks, numberProps }: { line: DiffLine } & LineProps) {
  const selected = (line.kind !== "add" && inRange(range, "old", line.old)) || (line.kind !== "del" && inRange(range, "new", line.new));
  const mark = markOf(marks, line);

  return (
    <tr
      data-selected={selected || undefined}
      data-commented={mark.bar ? (mark.tint ? "hot" : "") : undefined}
      className={clsx(
        "group",
        selected ? selectedBg : mark.tint ? hotBg : line.kind === "add" ? "bg-[#13291c]" : line.kind === "del" ? "bg-[#2e1517]" : "",
      )}
    >
      {line.kind !== "add" ? (
        <LineNumber side="old" n={line.old} numberProps={numberProps} className={clsx("w-11 pl-2 !pr-1.5", mark.bar)} />
      ) : (
        <td className={clsx("w-11", mark.bar)} />
      )}
      {line.kind !== "del" ? <LineNumber side="new" n={line.new} numberProps={numberProps} className="w-10" /> : <td className="w-10" />}
      {/* On a phone long lines wrap: no sideways scrolling to read a line. */}
      <td className="pr-4 align-top whitespace-pre text-fg-2 max-sm:pr-2 max-sm:whitespace-pre-wrap max-sm:[overflow-wrap:anywhere]">
        <span className={clsx("mr-2 select-none", line.kind === "add" ? "text-done" : line.kind === "del" ? "text-danger" : "text-subtle")}>
          {line.kind === "add" ? "+" : line.kind === "del" ? "−" : " "}
        </span>
        <Code line={line} colors={colors} />
      </td>
    </tr>
  );
}

/** A comment on the new side at the lines of `lines` that read as its lines did, the nearest such if they moved. */
function anchoredThen(c: ReviewComment, lines: DiffLine[]): ReviewComment {
  const want = c.line_text.replace(/\n$/, "").split("\n");

  if (c.side !== "new" || !c.line_text.trim()) return c;
  const text = new Map(lines.flatMap((l) => (l.kind === "del" ? [] : [[l.new, l.text] as const])));
  const at = (n: number) => want.every((w, i) => text.get(n + i) === w);

  if (at(c.line)) return c;
  const found = [...text.keys()].filter(at).sort((a, b) => Math.abs(a - c.line) - Math.abs(b - c.line))[0];

  if (found === undefined) return c;

  return { ...c, line: found, end_line: c.end_line === null ? null : found + (c.end_line - c.line) };
}

/** What to do with selected lines. */
export function SelectionBar({
  range,
  onComment,
  onAsk,
  onClear,
}: {
  range: LineRange;
  onComment?: () => void;
  onAsk: () => void;
  onClear: () => void;
}) {
  return (
    <div className="flex items-center gap-2 font-sans text-[13px] [&>button]:shrink-0">
      <span className="min-w-0 flex-1 truncate text-muted">
        {range.side === "old" ? `Old ${rangeLabel(range)}` : rangeLabel(range).replace(/^l/, "L")}
      </span>
      {onComment && (
        <Button onClick={onComment}>
          <MessageSquarePlus size={14} aria-hidden="true" /> Comment
        </Button>
      )}
      <Button variant="primary" onClick={onAsk} aria-label="Ask an agent">
        <MessageCircleQuestion size={14} aria-hidden="true" /> Ask
      </Button>
      <button type="button" onClick={onClear} aria-label="Clear the selection" className="rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg">
        <X size={14} aria-hidden="true" />
      </button>
    </div>
  );
}

function CommentComposer({
  projectId,
  worktreeId,
  path,
  range,
  text,
  onDone,
}: {
  projectId: string;
  worktreeId: string;
  path: string;
  range: LineRange;
  /** The commented lines' text. */
  text: string;
  onDone: () => void;
}) {
  const add = useAddComment(projectId, worktreeId);
  const [body, setBody] = useState("");

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!body.trim()) return;
    add.mutate(
      { path, side: range.side, line: range.from, end_line: range.to === range.from ? undefined : range.to, line_text: text, body },
      { onSuccess: onDone },
    );
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-2">
      {range.from !== range.to && <p className="text-[12px] text-muted">Comment on {rangeLabel(range)}</p>}
      <Textarea
        autoFocus
        rows={3}
        value={body}
        onChange={(e) => setBody(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) submit(e);

          if (e.key === "Escape") onDone();
        }}
        placeholder="What should the agent change here?"
        aria-label="Comment"
      />
      <ErrorText error={add.error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={!body.trim() || add.isPending}>
          Add comment
        </Button>
      </div>
    </form>
  );
}

function CommentCard({
  projectId,
  worktreeId,
  comment: c,
  showLine,
  readOnly,
}: {
  projectId: string;
  worktreeId: string;
  comment: ReviewComment;
  showLine?: boolean;
  /** On code of the past: as written, without today's status or actions. */
  readOnly?: boolean;
}) {
  const edit = useEditComment(projectId, worktreeId);
  const remove = useDeleteComment(projectId, worktreeId);
  const [editing, setEditing] = useState(false);
  const [body, setBody] = useState(c.body);
  useEffect(() => setBody(c.body), [c.body]);
  const sent = c.sent_at !== null;
  const changed = c.code_changed_at !== null;
  const thread = isThread(c);
  const resolved = c.resolved_at !== null;
  const [folded, setFolded] = useState(resolved);
  useEffect(() => setFolded(resolved), [resolved]);

  const sessions = useQuery({ ...sessionsQuery(projectId), enabled: !!c.author_session_id || c.replies.length > 0 || !!c.resolved_by_session }).data?.sessions;
  const agent = sessions?.find((s) => s.id === c.author_session_id);
  const me = useQuery(sessionQuery).data?.user.id;
  const mine = me === c.author_id && !c.author_session_id;
  const users = useQuery(usersQuery).data;
  const author = users?.find((u) => u.id === c.author_id);

  // Who did something on the thread: an agent by its role and number, a person by name.
  const who = (session: string | null, user: string | null) => {
    if (session) {
      const s = sessions?.find((x) => x.id === session);

      // The number is the agent's (session #2), not a round: say so.
      return s ? `${s.role ? `${s.role[0]!.toUpperCase()}${s.role.slice(1)} (agent #${s.number})` : `Agent #${s.number}`}` : "An agent";
    }

    if (user === me) return "you";
    const u = users?.find((x) => x.id === user);

    return u ? displayName(u) : "someone";
  };

  // On a moment of the past: the thread as it stood then; what came later is greyed out.
  const asOf = useAsOf();
  const resolvedLater = isLater(asOf, c.resolved_at);
  // A moment of the past is looked at, not changed: no editing, deleting or answering there.
  const fixedView = readOnly || asOf !== null;
  const answer = [...c.replies].reverse().find((r) => r.kind !== null && !isLater(asOf, r.created_at))?.kind ?? null;
  // Its code changing, which the code of then can't show.
  const codeChange = useCodeChanges().get(c.id);
  const codeChangedLater = codeChange && isLater(asOf, codeChange.at);

  const status = asOf !== null && thread
    ? resolved && !resolvedLater
      ? { label: `Resolved by ${who(c.resolved_by_session, c.resolved_by_user)}`, tone: "text-done" }
      : answer
        ? { label: `Answered · ${KIND_LABEL[answer]}`, tone: answer === "fixed" ? "text-working" : "text-waiting" }
        : { label: "Open then", tone: "text-subtle" }
    : readOnly
    ? null
    : !thread
      ? changed
        ? { label: "Outdated: the code changed since", tone: "text-waiting" }
        : null
      : resolved
        ? { label: `Resolved by ${who(c.resolved_by_session, c.resolved_by_user)}`, tone: "text-done" }
        : answer
          ? { label: `Answered · ${KIND_LABEL[answer]}`, tone: answer === "fixed" ? "text-working" : "text-waiting" }
          : { label: "Open", tone: "text-subtle" };

  return (
    <div
      className={clsx(
        "rounded-lg border px-3 py-2",
        thread ? "border-line bg-surface" : "border-[#5a4520] bg-waiting-soft/30",
        resolved && !readOnly && "opacity-80",
      )}
    >
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-subtle">
        {c.author_session_id ? (
          <span className="inline-flex items-center gap-1 font-medium text-[#c49bff]">
            <Bot size={12} aria-hidden="true" />
            Reviewer{agent ? ` (agent #${agent.number})` : ""}
          </span>
        ) : (
          <span className={sent || readOnly ? "" : "font-medium text-waiting"}>
            {readOnly ? "Comment" : sent ? `Sent ${ago(c.sent_at!)}` : "Draft"}
          </span>
        )}
        {c.author_session_id && sent && !readOnly && <span>sent {ago(c.sent_at!)}</span>}
        {!mine && !c.author_session_id && author && <span>by {displayName(author)}</span>}
        {status && <span className={status.tone}>· {status.label}</span>}
        {thread && !readOnly && !resolved && changed && <span>· code changed since</span>}
        {codeChange && asOf !== null && (
          <span className={codeChangedLater ? "opacity-60" : undefined} title={codeChangedLater ? "After this moment" : undefined}>
            · code changed {codeChangedLater ? "later " : ""}at {codeChange.label}
          </span>
        )}
        {resolvedLater && (
          <span className="opacity-60" title="After this moment">
            · resolved later by {who(c.resolved_by_session, c.resolved_by_user)}
          </span>
        )}
        {(showLine || c.end_line !== null) && (
          <span className="font-mono">
            {c.side === "old" ? (c.end_line !== null ? "old " : "removed ") : ""}
            {rangeLabel({ from: c.line, to: c.end_line ?? c.line })}
          </span>
        )}
        <span className="flex-1" />
        {!readOnly && resolved && (
          <button
            type="button"
            aria-expanded={!folded}
            onClick={() => setFolded((f) => !f)}
            className="rounded px-1.5 py-1 hover:text-fg max-sm:min-h-11"
          >
            {folded ? "Show" : "Fold"}
          </button>
        )}
        {!fixedView && !sent && !editing && mine && (
          <button type="button" aria-label="Edit comment" onClick={() => setEditing(true)} className="rounded p-1 hover:text-fg">
            <Pencil size={12} aria-hidden="true" />
          </button>
        )}
        {!fixedView && (
          <button type="button" aria-label="Delete comment" onClick={() => remove.mutate(c.id)} className="rounded p-1 hover:text-fg">
            <Trash2 size={12} aria-hidden="true" />
          </button>
        )}
      </div>
      {folded && !readOnly ? (
        <p className="mt-0.5 truncate text-[12px] text-subtle">{c.body.split("\n")[0]}</p>
      ) : (
        <>
      {(showLine || changed) && c.line_text.trim() && (
        <pre className="mt-1 max-h-24 overflow-auto font-mono text-[12px] whitespace-pre-wrap text-muted">{c.line_text}</pre>
      )}
      {editing ? (
        <form
          className="mt-1.5 flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            edit.mutate({ id: c.id, body }, { onSuccess: () => setEditing(false) });
          }}
        >
          <Textarea autoFocus rows={3} value={body} onChange={(e) => setBody(e.target.value)} aria-label="Comment" />
          <ErrorText error={edit.error} />
          <div className="flex justify-end gap-2">
            <Button onClick={() => setEditing(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={!body.trim() || edit.isPending}>
              Save
            </Button>
          </div>
        </form>
      ) : (
        <Markdown className="mt-0.5 text-fg-2 [&_p]:whitespace-pre-wrap">{c.body}</Markdown>
      )}
      {c.replies.length > 0 && (
        <ol aria-label="Replies" className="mt-2 flex flex-col gap-2 border-l-2 border-line pl-3">
          {c.replies.map((r) => (
            <Reply key={r.id} reply={r} who={who(r.author_session_id, r.author_id)} later={isLater(asOf, r.created_at)} />
          ))}
        </ol>
      )}
      {thread && !fixedView && <ThreadActions projectId={projectId} worktreeId={worktreeId} comment={c} />}
        </>
      )}
    </div>
  );
}

/** What an agent that worked on a comment did with it. */
const KIND_LABEL: Record<ReplyKind, string> = { fixed: "Fixed", wont_fix: "Won't fix", question: "Question" };

/** A comment that went out, or a reviewer's: a thread to answer and resolve. */
const isThread = (c: ReviewComment) => c.sent_at !== null || c.author_session_id !== null;

function Reply({ reply: r, who, later }: { reply: ReviewReply; who: string; later: boolean }) {
  return (
    <li className={clsx("flex flex-col gap-0.5", later && "opacity-45")} title={later ? "After this moment" : undefined}>
      <div className="flex flex-wrap items-center gap-x-2 text-[11px] text-subtle">
        <span className={clsx("inline-flex items-center gap-1 font-medium", r.author_session_id ? "text-[#c49bff]" : "text-fg-2")}>
          {r.author_session_id && <Bot size={12} aria-hidden="true" />}
          {who[0]!.toUpperCase() + who.slice(1)}
        </span>
        {r.kind && (
          <span
            className={clsx(
              "rounded px-1.5 py-px font-medium",
              r.kind === "fixed" ? "bg-working/15 text-working" : "bg-waiting-soft text-waiting",
            )}
          >
            {KIND_LABEL[r.kind]}
          </span>
        )}
        <span>{ago(r.created_at)}</span>
        {later && <span className="rounded border border-line px-1 font-mono text-[10px] tracking-wide uppercase">later</span>}
      </div>
      <Markdown className="text-fg-2 [&_p]:whitespace-pre-wrap">{r.body}</Markdown>
    </li>
  );
}

/** Reply to a thread, resolve it or open it again: for people, on any thread. */
function ThreadActions({ projectId, worktreeId, comment: c }: { projectId: string; worktreeId: string; comment: ReviewComment }) {
  const reply = useReplyToComment(projectId, worktreeId);
  const resolve = useResolveComment(projectId, worktreeId);
  const [writing, setWriting] = useState(false);
  const [body, setBody] = useState("");
  const resolved = c.resolved_at !== null;

  const send = (e: FormEvent) => {
    e.preventDefault();
    reply.mutate(
      { id: c.id, body },
      {
        onSuccess: () => {
          setBody("");
          setWriting(false);
        },
      },
    );
  };

  return (
    <div className="mt-2 flex flex-col gap-2">
      {writing && (
        <form onSubmit={send} className="flex flex-col gap-2">
          <Textarea autoFocus rows={2} value={body} onChange={(e) => setBody(e.target.value)} aria-label="Reply" placeholder="Reply…" />
          <div className="flex justify-end gap-2">
            <Button onClick={() => setWriting(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={!body.trim() || reply.isPending}>
              Reply
            </Button>
          </div>
        </form>
      )}
      <ErrorText error={reply.error ?? resolve.error} />
      {!writing && (
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setWriting(true)}>Reply</Button>
          <Button onClick={() => resolve.mutate({ id: c.id, resolved: !resolved })} disabled={resolve.isPending}>
            {resolved ? <RotateCcw size={14} aria-hidden="true" /> : <Check size={14} aria-hidden="true" />}
            {resolved ? "Reopen" : "Resolve"}
          </Button>
        </div>
      )}
    </div>
  );
}

/** Sends the draft comments to a running session of the worktree. */
function SendBar({
  projectId,
  worktreeId,
  drafts,
  preferred,
}: {
  projectId: string;
  worktreeId: string;
  drafts: number;
  preferred?: string;
}) {
  const sessions = useQuery(sessionsQuery(projectId));
  const send = useSendComments(projectId, worktreeId);
  const running = (sessions.data?.sessions ?? []).filter((s) => s.state !== "exited");

  // Sessions working in this worktree first.
  const targets: AgentSession[] = [
    ...running.filter((s) => s.worktree_id === worktreeId),
    ...running.filter((s) => s.worktree_id !== worktreeId),
  ];

  const [target, setTarget] = useState<string>("");

  const chosen =
    targets.find((s) => s.id === target) ?? targets.find((s) => s.id === preferred) ?? targets.find((s) => s.worktree_id === worktreeId) ?? targets[0];

  if (drafts === 0) return <span className="flex-1" />;
  const comments = `${drafts} ${drafts === 1 ? "comment" : "comments"}`;


  return (
    <div className="flex flex-1 flex-wrap items-center justify-end gap-2">
      <ErrorText error={send.error} />
      {targets.length === 0 ? (
        <span className="text-[12px] text-subtle">
          <span className="text-waiting">{comments}</span> · Start a session to send them to.
        </span>
      ) : (
        // One button: what it sends, and to which agent (the list of them behind "#1 ▾").
        <div role="group" aria-label="Send the comments" className="flex max-sm:flex-1">
          <Button
            variant="primary"
            disabled={!chosen || chosen.state === "waiting" || send.isPending}
            title={chosen?.state === "waiting" ? "The agent is waiting for an answer in its terminal" : `To #${chosen?.number} ${chosen?.title ?? ""}`}
            onClick={() => chosen && send.mutate(chosen.id)}
            className="rounded-r-none whitespace-nowrap max-sm:flex-1"
          >
            <Send size={14} aria-hidden="true" /> Send {comments}
          </Button>
          <Dropdown
            id={`send-to-${worktreeId}`}
            aria-label="Send to"
            heading="Send to"
            title={chosen ? `To #${chosen.number} ${chosen.title}` : undefined}
            value={chosen?.id ?? ""}
            onChange={setTarget}
            options={targets.map((s) => ({
              value: s.id,
              label: `#${s.number} ${s.title}`,
              description: s.state === "waiting" ? "needs you" : harnessAndModel(s),
            }))}
            className="inline-flex min-h-9 items-center gap-1 rounded-r-md border-l border-on-accent/25 bg-accent px-2.5 text-[13px] font-bold text-on-accent hover:brightness-110 max-sm:min-h-11"
          >
            #{chosen?.number}
            <ChevronDown size={14} aria-hidden="true" />
          </Dropdown>
        </div>
      )}
    </div>
  );
}
