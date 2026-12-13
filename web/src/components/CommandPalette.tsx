import { Fragment, useMemo, useState, type ReactNode } from "react";
import { Command } from "cmdk";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useParams, useRouterState } from "@tanstack/react-router";
import { FileText, FolderGit2, LogOut, Plus, Settings, Settings2, Workflow as WorkflowIcon } from "lucide-react";

import { getLastProject } from "../lastProject";
import { modelName } from "../models";
import { samePageIn } from "../nav";
import { useApps } from "./useApps";
import { useSettingsPages } from "./SettingsLinks";
import { agentsQuery, boardQuery, pathsQuery, projectsQuery, worktreesQuery } from "../queries";
import { StateDot } from "./StateDot";
import { stateName } from "../workflows";

const itemClass =
  "flex min-h-10 cursor-pointer items-center gap-3 rounded-lg px-3 text-fg-2 data-[selected=true]:bg-[#2a1d12] data-[selected=true]:text-fg";

const groupClass =
  "text-subtle [&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:pt-2.5 [&_[cmdk-group-heading]]:pb-1 [&_[cmdk-group-heading]]:font-mono [&_[cmdk-group-heading]]:text-[10px] [&_[cmdk-group-heading]]:tracking-[0.1em]";

/** Files shown at most; the finder is for jumping, not browsing. */
const MAX_FILES = 30;

/**
 * ⌘K: tasks, agents and files of the current project, apps, projects and
 * actions. What was typed can become a new task.
 */
export function CommandPalette({
  open,
  onOpenChange,
  onLogout,
  onNewTask,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onLogout: () => void;
  onNewTask: (title: string) => void;
}) {
  const navigate = useNavigate();
  const apps = useApps();
  const settingsPages = useSettingsPages();
  const params = useParams({ strict: false });
  const projectId = params.projectId ?? getLastProject();
  const [query, setQuery] = useState("");
  const projects = useQuery({ ...projectsQuery, enabled: open });
  const board = useQuery({ ...boardQuery(projectId ?? ""), enabled: open && !!projectId });
  const agents = useQuery({ ...agentsQuery, enabled: open });
  const worktrees = useQuery({ ...worktreesQuery(projectId ?? ""), enabled: open && !!projectId });
  const worktree = worktrees.data?.find((w) => w.is_main) ?? worktrees.data?.[0];

  const paths = useQuery({
    ...pathsQuery(projectId ?? "", worktree?.id ?? ""),
    enabled: open && !!worktree && query.trim().length >= 2,
  });

  const leaf = useRouterState({ select: (st) => st.matches.at(-1)?.routeId ?? "" });

  const run = (action: () => void) => {
    onOpenChange(false);
    setQuery("");
    action();
  };

  const q = query.trim().toLowerCase();

  const files = useMemo(() => {
    if (q.length < 2) return [];
    const scored: [number, string][] = [];

    for (const p of paths.data?.paths ?? []) {
      const lower = p.toLowerCase();
      const at = lower.indexOf(q);

      if (at < 0) continue;
      // Matches in the file name first, then shorter paths.
      const name = lower.lastIndexOf("/") + 1;
      scored.push([(at >= name ? 0 : 1000) + p.length, p]);

      if (scored.length > 2000) break;
    }

    return scored
      .sort((a, b) => a[0] - b[0])
      .slice(0, MAX_FILES)
      .map(([, p]) => p);
  }, [paths.data, q]);

  // In number order, as people refer to them (#1, #2, …), not the board's order.
  const tasks = useMemo(() => [...(board.data?.tasks ?? [])].sort((a, b) => a.number - b.number), [board.data?.tasks]);
  const data = board.data;

  return (
    <Command.Dialog
      open={open}
      onOpenChange={(o) => {
        onOpenChange(o);

        if (!o) setQuery("");
      }}
      label="Command palette"
      // Plain substring matching: fuzzy matches of short words are mostly noise.
      filter={(value, search, keywords) =>
        [value, ...(keywords ?? [])].some((v) => v.toLowerCase().includes(search.trim().toLowerCase())) ? 1 : 0
      }
      overlayClassName="fixed inset-0 z-50 bg-black/60"
      contentClassName="fixed inset-x-3 top-[12vh] z-50 mx-auto max-w-2xl overflow-hidden rounded-xl border border-line-strong bg-panel shadow-[0_30px_60px_-20px_#000]"
    >
      <div className="flex items-center gap-3 border-b border-line px-4">
        <span className="text-lg text-accent" aria-hidden="true">
          ›
        </span>
        <Command.Input
          value={query}
          onValueChange={setQuery}
          placeholder="Search tasks, agents, files, or run a command…"
          className="h-13 w-full bg-transparent text-[16px] text-fg outline-none placeholder:text-subtle focus-visible:outline-none"
        />
        <kbd className="font-mono text-[11px] text-subtle max-sm:hidden">esc</kbd>
      </div>
      <Command.List className="max-h-[60vh] overflow-auto p-2">
        <Command.Empty className="px-3 py-6 text-center text-subtle">No results.</Command.Empty>

        {projectId && tasks.length > 0 && (
          <Command.Group heading="TASKS" className={groupClass}>
            {tasks.map((t) => (
              <Command.Item
                key={t.id}
                value={`task #${t.number} ${t.title} ${t.labels.join(" ")} ${t.external_ref ?? ""}`}
                onSelect={() => run(() => void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId: t.id } }))}
                className={itemClass}
              >
                <span className="w-9 shrink-0 font-mono text-[12px] text-subtle">#{t.number}</span>
                <span className="min-w-0 flex-1 truncate">
                  <Highlight text={t.title} query={q} />
                </span>
                {t.external_ref && <span className="shrink-0 font-mono text-[11px] text-muted">{t.external_ref}</span>}
                <span className="shrink-0 font-mono text-[11px] text-subtle">{data ? stateName(data, t) : t.state}</span>
              </Command.Item>
            ))}
          </Command.Group>
        )}

        {(agents.data?.length ?? 0) > 0 && (
          <Command.Group heading="AGENTS" className={groupClass}>
            {agents.data?.map((a) => (
              <Command.Item
                key={a.id}
                value={`agent #${a.number} ${a.title} ${a.task?.title ?? ""} ${a.project_name}`}
                onSelect={() =>
                  run(() => void navigate({ to: "/p/$projectId/sessions/$sessionId", params: { projectId: a.project_id, sessionId: a.id } }))
                }
                className={itemClass}
              >
                <StateDot state={a.state} />
                <span className="min-w-0 flex-1 truncate">
                  <span className="mr-1.5 font-mono text-[12px] text-subtle">#{a.number}</span>
                  <Highlight text={a.task ? `${a.title} — ${a.task.title}` : a.title} query={q} />
                </span>
                <span className="shrink-0 font-mono text-[11px] text-subtle">
                  {a.project_name} · {a.model ? modelName(a.model) : a.harness}
                </span>
              </Command.Item>
            ))}
          </Command.Group>
        )}

        <Command.Group heading="GO TO" className={groupClass}>
          {projectId &&
            apps
              .filter((a) => a.app !== "settings")
              .map(({ app, label, icon: Icon }) => (
                <Command.Item
                  key={app}
                  value={`go to ${label}`}
                  // SAFETY: Stithy's own apps; the typed routes don't take the app as a variable.
                  onSelect={() => run(() => void navigate({ to: `/p/${projectId}/${app}` as never }))}
                  className={itemClass}
                >
                  <Icon size={16} aria-hidden="true" /> {label}
                </Command.Item>
              ))}
          {projectId && (
            <Command.Item
              value="go to Workflow"
              keywords={["columns", "states", "library", "templates", "blocks"]}
              onSelect={() => run(() => void navigate({ to: "/p/$projectId/workflow", params: { projectId }, search: {} }))}
              className={itemClass}
            >
              <WorkflowIcon size={16} aria-hidden="true" /> Workflow
            </Command.Item>
          )}
        </Command.Group>
        <Command.Group heading="SETTINGS" className={groupClass}>
          <Command.Item value="go to Settings" onSelect={() => run(() => void navigate({ to: "/settings" }))} className={itemClass}>
            <Settings size={16} aria-hidden="true" /> Settings
          </Command.Item>
          {settingsPages.map(({ label, hint, to, icon: Icon }) => (
            <Command.Item
              key={to}
              value={`settings ${label}`}
              keywords={[hint]}
              // SAFETY: Stithy's settings pages and plugins' (/apps/…), by their paths.
              onSelect={() => run(() => void navigate({ to: to as never }))}
              className={itemClass}
            >
              <Icon size={16} aria-hidden="true" />
              <span className="flex-1">{label}</span>
              <span className="shrink-0 font-mono text-[11px] text-subtle">Settings</span>
            </Command.Item>
          ))}
          {projectId && (
            <Command.Item
              value="settings Project settings"
              keywords={["connections", "imports", "budget", "sandbox", "assistant", "members"]}
              onSelect={() => run(() => void navigate({ to: "/p/$projectId/settings", params: { projectId } }))}
              className={itemClass}
            >
              <Settings2 size={16} aria-hidden="true" /> Project settings
            </Command.Item>
          )}
        </Command.Group>
        <Command.Group heading="PROJECTS" className={groupClass}>
          {projects.data?.map((p) => (
            <Command.Item
              key={p.id}
              value={`project ${p.name}`}
              onSelect={() => run(() => void navigate({ to: samePageIn(leaf), params: { projectId: p.id } }))}
              className={itemClass}
            >
              <FolderGit2 size={16} aria-hidden="true" /> {p.name}
            </Command.Item>
          ))}
          <Command.Item value="All projects add project" onSelect={() => run(() => void navigate({ to: "/projects" }))} className={itemClass}>
            <FolderGit2 size={16} aria-hidden="true" /> All projects…
          </Command.Item>
        </Command.Group>

        {projectId && worktree && files.length > 0 && (
          <Command.Group heading="FILES" className={groupClass}>
            {files.map((p) => (
              <Command.Item
                key={p}
                value={`file ${p}`}
                onSelect={() =>
                  run(
                    () =>
                      void navigate({ to: "/p/$projectId/code", params: { projectId }, search: { worktree: worktree.id, path: p, view: "files" } }),
                  )
                }
                className={itemClass}
              >
                <FileText size={15} className="shrink-0 text-subtle" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate font-mono text-[13px]">
                  <Highlight text={p} query={q} />
                </span>
              </Command.Item>
            ))}
          </Command.Group>
        )}

        <Command.Group heading="ACTIONS" className={groupClass}>
          {projectId && (
            // Always listed, whatever was typed: it creates a task named after it.
            <Command.Item
              value={`new task ${query}`}
              keywords={[query]}
              onSelect={() => run(() => onNewTask(query.trim()))}
              className={itemClass}
            >
              <Plus size={16} aria-hidden="true" />
              <span className="flex-1">{query.trim() ? `New task “${query.trim()}”` : "New task"}</span>
              <kbd className="font-mono text-[11px] text-subtle">C</kbd>
            </Command.Item>
          )}
          <Command.Item value="Log out" onSelect={() => run(onLogout)} className={itemClass}>
            <LogOut size={16} aria-hidden="true" /> Log out
          </Command.Item>
        </Command.Group>
      </Command.List>
    </Command.Dialog>
  );
}

/** The text with the first match of `query` in ember. */
function Highlight({ text, query }: { text: string; query: string }): ReactNode {
  // Code in backticks shows as code, as on the board; the match is marked in each part.
  return text.split(/(`[^`\n]+`)/).map((part, i) => {
    const code = part.length > 2 && part.startsWith("`") && part.endsWith("`");
    const shown = code ? part.slice(1, -1) : part;
    const at = query ? shown.toLowerCase().indexOf(query) : -1;

    const marked =
      at < 0 ? (
        shown
      ) : (
        <>
          {shown.slice(0, at)}
          <b className="font-semibold text-[#ffb98a]">{shown.slice(at, at + query.length)}</b>
          {shown.slice(at + query.length)}
        </>
      );

    return code ? (
      <code key={i} className="rounded bg-surface-2 px-1 py-px font-mono text-[0.9em]">
        {marked}
      </code>
    ) : (
      <Fragment key={i}>{marked}</Fragment>
    );
  });
}
