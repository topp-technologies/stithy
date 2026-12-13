import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { getRouteApi, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowLeft, ChevronDown, ChevronRight, File, Folder, Plus, RefreshCw, Trash2 } from "lucide-react";

import type { FileChange, WorktreeView } from "../api";
import { ChangesView, kindLabel, SelectionBar } from "../components/ChangesView";
import { MoreMenu } from "../components/MoreMenu";
import { WorktreeDialog } from "../components/WorktreeDialog";
import { ErrorText, PageHeader, Select } from "../components/ui";
import { askWithOption } from "../components/Confirm";
import { highlight, languageName } from "../highlight";
import { useLineSelection } from "../lineSelection";
import { AskAgent } from "../components/AskAgent";
import { shortModelName } from "../models";
import {
  boardQuery,
  changesQuery,
  dirQuery,
  draftsQuery,
  fileQuery,
  projectsQuery,
  sessionsQuery,
  useRemoveWorktree,
  useSyncWorktrees,
  worktreesQuery,
} from "../queries";
import { heldWorktrees, worktreeLabel } from "../worktree";
import { isDone } from "../workflows";

const route = getRouteApi("/app/p/$projectId/code");

export type CodeView = "changes" | "files";

const pending = (wt: WorktreeView) => (wt.status ? wt.status.changed + wt.status.untracked : 0);

/** A worktree's code: what changed (to review and comment on) and its files; the worktrees themselves in the picker. */
export function CodePage() {
  const { projectId } = route.useParams();
  const { worktree, path, view = "changes" } = route.useSearch();
  const navigate = useNavigate();
  const project = useQuery(projectsQuery).data?.find((p) => p.id === projectId);
  const worktrees = useQuery(worktreesQuery(projectId));
  const drafts = useQuery(draftsQuery(projectId));
  const board = useQuery(boardQuery(projectId));
  const data = board.data;
  const held = heldWorktrees(data?.tasks ?? [], (t) => !!data && isDone(data, t));
  const sync = useSyncWorktrees(projectId);
  const remove = useRemoveWorktree(projectId);
  const [creating, setCreating] = useState(false);

  const list = worktrees.data ?? [];

  // Without a choice: the first one with comments or changes, else the one whose task changed last
  // (the main worktree, usually clean, opened on "Nothing uncommitted").
  const recent = list
    .filter((w) => held.has(w.id))
    .sort((a, b) => Number(held.get(b.id)!.updated_at) - Number(held.get(a.id)!.updated_at))[0];

  const chosen =
    list.find((w) => w.id === worktree) ??
    list.find((w) => (drafts.data?.[w.id] ?? 0) > 0) ??
    list.find((w) => pending(w) > 0) ??
    recent ??
    list[0];

  const go = (search: { worktree?: string; path?: string; view?: CodeView }) =>
    void navigate({
      to: "/p/$projectId/code",
      params: { projectId },
      search: { ...search, view: search.view === "files" ? "files" : undefined },
      replace: !search.path,
    });

  const removeChosen = async () => {
    if (!chosen || chosen.is_main) return;
    // The list's status can be older than the files: ask git again before deciding what to warn about.
    const fresh = (await worktrees.refetch()).data?.find((w) => w.id === chosen.id) ?? chosen;
    const dirty = pending(fresh) > 0;

    const branch = chosen.branch;
    const kept = branch ? `The branch ${branch} is kept, unless you tick the box.` : "";

    const answer = await askWithOption({
      title: dirty ? `Remove worktree ${chosen.name} and its uncommitted changes?` : `Remove worktree ${chosen.name}?`,
      text: `${dirty ? "The uncommitted changes are discarded. " : ""}${kept}`.trim() || undefined,
      // Deleting it loses commits that aren't pushed or merged: never by default.
      option: branch ? `Delete the branch ${branch} too` : "",
      confirm: "Remove",
      danger: true,
    });

    if (answer) remove.mutate({ id: chosen.id, force: dirty, deleteBranch: answer.ticked && !!branch }, { onSuccess: () => go({ view }) });
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader title="Code" appTitle>
        <label htmlFor="code-worktree" className="sr-only">
          Worktree
        </label>
        <Select
          id="code-worktree"
          value={chosen?.id ?? ""}
          onChange={(e) => go({ worktree: e.target.value, view })}
          className="min-w-0 flex-1 md:hidden"
        >
          {list.map((w) => (
            <option key={w.id} value={w.id}>
              {worktreeLabel(w)}
            </option>
          ))}
        </Select>
        <div role="tablist" aria-label="View" className="flex shrink-0 rounded-lg border border-line p-0.5">
          {(["changes", "files"] as const).map((v) => (
            <button
              key={v}
              type="button"
              role="tab"
              aria-selected={v === view}
              onClick={() => go({ worktree: chosen?.id, view: v })}
              className={clsx(
                "min-h-8 rounded-md px-3 text-[13px] max-sm:min-h-10 max-sm:px-2.5",
                v === view ? "bg-surface-2 font-medium text-fg" : "text-muted hover:text-fg",
              )}
            >
              {v === "changes" ? "Changes" : "Files"}
            </button>
          ))}
        </div>
        <MoreMenu
          label="Worktrees"
          items={[
            { label: "New worktree", icon: <Plus size={15} aria-hidden="true" />, onSelect: () => setCreating(true) },
            {
              label: "Refresh worktrees",
              icon: <RefreshCw size={15} aria-hidden="true" />,
              onSelect: () => sync.mutate(),
              disabled: sync.isPending,
            },
            {
              label: chosen ? `Remove ${chosen.name}` : "Remove worktree",
              icon: <Trash2 size={15} aria-hidden="true" />,
              onSelect: removeChosen,
              disabled: !chosen || chosen.is_main,
              title: chosen?.is_main ? "The main worktree is the project's folder" : undefined,
              danger: true,
            },
          ]}
        />
      </PageHeader>
      <ErrorText error={worktrees.error ?? remove.error ?? sync.error} />
      <div className="flex min-h-0 flex-1">
        <nav aria-label="Worktrees" className="hidden w-64 shrink-0 flex-col gap-1 overflow-auto border-r border-line p-2 md:flex">
          <h2 className="px-2 pt-1 pb-1.5 text-[11px] tracking-wide text-subtle">WORKTREES</h2>
          {list.map((w) => {
            const task = held.get(w.id);
            const n = drafts.data?.[w.id] ?? 0;
            const st = w.status;

            return (
              <button
                key={w.id}
                type="button"
                aria-current={w.id === chosen?.id ? "true" : undefined}
                title={w.path}
                onClick={() => go({ worktree: w.id, view })}
                className={clsx(
                  "flex flex-col gap-0.5 rounded-lg px-2.5 py-2 text-left",
                  w.id === chosen?.id ? "bg-surface-2" : "hover:bg-surface",
                )}
              >
                <span className="truncate font-mono text-[12.5px] text-fg">{worktreeLabel(w)}</span>
                <span className="flex flex-wrap gap-x-2 text-[11px] text-subtle">
                  {w.is_main && <span>main</span>}
                  {task && <span className="text-[#ffb98a]">task #{task.number}</span>}
                  {pending(w) > 0 && <span>{pending(w)} uncommitted</span>}
                  {st?.conflicted ? <span className="text-danger">{st.conflicted} conflicted</span> : null}
                  {st?.upstream && (st.ahead || st.behind) ? (
                    <span title={`vs ${st.upstream}`}>
                      ↑{st.ahead} ↓{st.behind}
                    </span>
                  ) : null}
                  {n > 0 && <span className="text-waiting">{n === 1 ? "1 comment" : `${n} comments`}</span>}
                  {!task && !pending(w) && !n && !w.is_main && <span>no changes</span>}
                </span>
              </button>
            );
          })}
        </nav>
        {chosen &&
          (view === "changes" ? (
            <ChangesView
              key={`${chosen.id}:${path ?? ""}`}
              projectId={projectId}
              worktreeId={chosen.id}
              main={chosen.is_main}
              initialPath={chosen.id === worktree ? path : undefined}
              className="min-w-0 flex-1"
            />
          ) : (
            <Files
              key={chosen.id}
              projectId={projectId}
              worktreeId={chosen.id}
              path={path}
              onOpen={(p) => go({ worktree: chosen.id, path: p, view: "files" })}
              onDiff={(p) => go({ worktree: chosen.id, path: p })}
            />
          ))}
      </div>
      {project && <WorktreeDialog project={project} open={creating} onClose={() => setCreating(false)} onCreated={(id) => go({ worktree: id, view })} />}
    </div>
  );
}

/** Read-only browser of a worktree's files, with what changed on its branch marked. */
function Files({
  projectId,
  worktreeId,
  path,
  onOpen,
  onDiff,
}: {
  projectId: string;
  worktreeId: string;
  path?: string;
  onOpen: (path?: string) => void;
  onDiff: (path: string) => void;
}) {
  // What changed on the worktree's branch (and isn't committed yet), to mark in the tree.
  const changes = useQuery(changesQuery(projectId, worktreeId, "branch"));

  const marks = useMemo(() => {
    const m = new Map<string, FileChange>();

    for (const f of changes.data?.files ?? []) m.set(f.path, f);

    return m;
  }, [changes.data]);

  return (
    <div className="flex min-h-0 min-w-0 flex-1">
      <nav
        aria-label="Files"
        className={clsx("shrink-0 overflow-auto border-line p-1.5 md:w-80 md:border-r", path ? "max-md:hidden" : "max-md:flex-1")}
      >
        <Tree projectId={projectId} worktreeId={worktreeId} dir="" depth={0} selected={path} marks={marks} onOpen={onOpen} />
      </nav>
      <section className={clsx("min-w-0 flex-1 flex-col overflow-auto", path ? "flex" : "max-md:hidden md:flex")}>
        {path ? (
          <FileView
            key={path}
            projectId={projectId}
            worktreeId={worktreeId}
            path={path}
            change={marks.get(path)}
            onBack={() => onOpen()}
            onDiff={() => onDiff(path)}
          />
        ) : (
          <p className="m-auto text-subtle">Choose a file.</p>
        )}
      </section>
    </div>
  );
}

function Tree({
  projectId,
  worktreeId,
  dir,
  depth,
  selected,
  marks,
  onOpen,
}: {
  projectId: string;
  worktreeId: string;
  dir: string;
  depth: number;
  selected?: string;
  /** Changed files by path. */
  marks: Map<string, FileChange>;
  onOpen: (path: string) => void;
}) {
  const entries = useQuery(dirQuery(projectId, worktreeId, dir));

  // Folders on the way to the open file start expanded.
  const [open, setOpen] = useState<Set<string>>(() => {
    const s = new Set<string>();
    const parts = selected?.split("/") ?? [];

    for (let i = 1; i < parts.length; i++) s.add(parts.slice(0, i).join("/"));

    return s;
  });

  const changedInside = (dirPath: string) => [...marks.keys()].some((p) => p.startsWith(`${dirPath}/`));

  if (entries.error) return <ErrorText error={entries.error} />;

  return (
    <ul className="flex flex-col">
      {entries.data?.map((e) => {
        const expanded = open.has(e.path);
        const mark = e.dir ? undefined : marks.get(e.path);

        return (
          <li key={e.path}>
            <button
              type="button"
              aria-expanded={e.dir ? expanded : undefined}
              aria-current={e.path === selected ? "true" : undefined}
              onClick={() => {
                if (!e.dir) return onOpen(e.path);
                setOpen((s) => {
                  const next = new Set(s);

                  if (next.has(e.path)) next.delete(e.path);
                  else next.add(e.path);

                  return next;
                });
              }}
              style={{ paddingLeft: 6 + depth * 14 }}
              className={clsx(
                "flex w-full min-h-7 items-center gap-1.5 rounded-md pr-2 text-left text-[12.5px] max-md:min-h-11",
                e.path === selected ? "bg-surface-2 text-fg" : "hover:bg-surface",
                e.ignored ? "text-subtle" : "text-fg-2",
              )}
            >
              {e.dir ? (
                <>
                  {expanded ? (
                    <ChevronDown size={13} className="shrink-0 text-subtle" aria-hidden="true" />
                  ) : (
                    <ChevronRight size={13} className="shrink-0 text-subtle" aria-hidden="true" />
                  )}
                  <Folder size={14} className="shrink-0 text-accent" aria-hidden="true" />
                </>
              ) : (
                <>
                  <span className="w-[13px] shrink-0" />
                  <File size={14} className="shrink-0 text-subtle" aria-hidden="true" />
                </>
              )}
              <span className={clsx("truncate", (mark || changedInside(e.path)) && "text-[#ffd58a]")}>{e.name}</span>
              {e.ignored && <span className="ml-auto shrink-0 text-[10.5px] text-subtle">ignored</span>}
              {mark ? (
                <span
                  title={kindLabel[mark.kind].title}
                  className={clsx("ml-auto shrink-0 font-mono text-[11px] font-semibold", kindLabel[mark.kind].color)}
                >
                  {kindLabel[mark.kind].short}
                </span>
              ) : (
                e.dir &&
                changedInside(e.path) && <span aria-label="Has changes" className="ml-auto size-1.5 shrink-0 rounded-full bg-waiting" />
              )}
            </button>
            {e.dir && expanded && (
              <Tree
                projectId={projectId}
                worktreeId={worktreeId}
                dir={e.path}
                depth={depth + 1}
                selected={selected}
                marks={marks}
                onOpen={onOpen}
              />
            )}
          </li>
        );
      })}
    </ul>
  );
}

function FileView({
  projectId,
  worktreeId,
  path,
  change,
  onBack,
  onDiff,
}: {
  projectId: string;
  worktreeId: string;
  path: string;
  change?: FileChange;
  onBack: () => void;
  onDiff: () => void;
}) {
  const file = useQuery(fileQuery(projectId, worktreeId, path));
  const sessions = useQuery(sessionsQuery(projectId));
  const content = file.data?.content?.replace(/\n$/, "") ?? null;
  const lines = content?.split("\n") ?? [];
  const [html, setHtml] = useState<string | null>(null);
  const selection = useLineSelection();
  const range = selection.range;
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!range) setAsking(false);
  }, [range]);
  useEffect(() => {
    setHtml(null);

    if (content === null) return;
    let live = true;
    void highlight(content, path).then((h) => live && setHtml(h));

    return () => {
      live = false;
    };
  }, [content, path]);

  // Changes in a worktree come from the agents working in it; name the latest.
  const agent = change
    ? sessions.data?.sessions.filter((s) => s.worktree_id === worktreeId).sort((a, b) => b.updated_at - a.updated_at)[0]
    : undefined;

  return (
    <div className="flex min-w-0 flex-col">
      <div className="sticky top-0 z-10 flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line bg-bg px-3 py-2 sm:px-5">
        <button
          type="button"
          onClick={onBack}
          aria-label="Back to the files"
          className="flex size-9 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-surface-2 md:hidden"
        >
          <ArrowLeft size={17} aria-hidden="true" />
        </button>
        <p className="min-w-0 flex-1 basis-40 truncate font-mono text-[13px] text-fg">
          <span className="text-subtle">{path.includes("/") ? `${path.slice(0, path.lastIndexOf("/") + 1)}` : ""}</span>
          {path.slice(path.lastIndexOf("/") + 1)}
        </p>
        {change && (
          <span className="shrink-0 font-mono text-[12px] text-waiting">
            {kindLabel[change.kind].title}
            {agent ? ` by agent #${agent.number}${agent.model ? ` (${shortModelName(agent.model)})` : ""}` : ""}
            <span className="ml-2 text-done">+{change.additions}</span> <span className="text-danger">−{change.deletions}</span>
          </span>
        )}
        {file.data && (
          <span className="shrink-0 font-mono text-[12px] text-subtle">
            {formatSize(file.data.size)}
            {languageName(path) ? ` · ${languageName(path)}` : ""}
          </span>
        )}
        {change && (
          <button type="button" onClick={onDiff} className="shrink-0 text-[13px] text-accent hover:underline">
            Show diff
          </button>
        )}
      </div>
      <ErrorText error={file.error} />
      {file.data?.too_large && <p className="p-6 text-center text-subtle">The file is too large to show.</p>}
      {file.data?.binary && <p className="p-6 text-center text-subtle">Binary file.</p>}
      {content !== null && (
        <div className="relative flex min-w-0 bg-[#0f0e0b] py-3 font-mono text-[12.5px] leading-[1.6]">
          {range && (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute inset-x-0 bg-[#3a2a12]"
              style={{ top: `calc(0.75rem + ${(range.from - 1) * 1.6}em)`, height: `${(range.to - range.from + 1) * 1.6}em` }}
            />
          )}
          <div className="relative shrink-0 pr-4 pl-3 text-right select-none">
            {lines.map((_, i) => (
              <button
                key={i}
                type="button"
                {...selection.handlers("new", i + 1)}
                aria-label={`Select line ${i + 1}`}
                className="block w-full cursor-pointer text-right text-[#5d554b] hover:text-fg aria-pressed:font-semibold aria-pressed:text-accent"
              >
                {i + 1}
              </button>
            ))}
          </div>
          <div className="relative min-w-0 flex-1">
            {html !== null ? (
              // highlight.js escapes the file's text; only its own spans are markup.
              <pre className="hljs overflow-x-auto pr-4 text-fg-2" dangerouslySetInnerHTML={{ __html: html }} />
            ) : (
              <pre className="overflow-x-auto pr-4 text-fg-2">{content}</pre>
            )}
          </div>
        </div>
      )}
      {content !== null && range && (
        // At the foot of the view, not over the code: the lines under the selection stay readable.
        <div className="sticky bottom-3 z-10 mx-3 mb-3 w-[min(44rem,calc(100%-1.5rem))] rounded-lg border border-line-strong bg-rail p-2.5 shadow-xl shadow-black/40">
          {asking ? (
            <AskAgent
              projectId={projectId}
              worktreeId={worktreeId}
              path={path}
              range={range}
              code={lines.slice(range.from - 1, range.to).join("\n")}
              onClose={() => {
                setAsking(false);
                selection.clear();
              }}
            />
          ) : (
            <SelectionBar range={range} onAsk={() => setAsking(true)} onClear={selection.clear} />
          )}
        </div>
      )}
    </div>
  );
}

function formatSize(n: number) {
  if (n < 1024) return `${n} B`;

  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;

  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}
