import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Link, useParams, useRouterState } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronDown, Search, Settings, Store } from "lucide-react";

import { AgentStatus, useAgentGroups } from "./AgentStatus";
import { AssistantButton } from "./AssistantButton";
import { useWideScreen } from "./SidePanel";
import { setAssistantPanel, useAssistantPanel } from "../assistantPanel";
import { AppLink } from "./AppLink";
import { PluginBadge } from "./PluginBadge";
import { useApps } from "./useApps";
import { Logo } from "./Logo";
import { ProjectSwitcher } from "./ProjectSwitcher";
import { UserMenu } from "./UserMenu";
import { usePanelApp } from "../panelApp";
import { TutorialPill } from "../tutorial/Tour";
import { InboxButton } from "./Inbox";

/**
 * The bar on top of every page (≥640px): project, apps, the agents of all
 * projects, search, settings and the account.
 */
export function TopBar({ onSearch }: { onSearch: () => void }) {
  const current = useCurrentApp();
  const groups = useAgentGroups();
  const busy = groups.waiting.length + groups.working.length;
  // Outside a project (all projects, settings) the tabs would lead into whichever project was last,
  // without saying which: the project menu beside them picks one first.
  const projectId = useParams({ strict: false }).projectId;
  const inProject = !!projectId;

  return (
    <header className="hidden h-14 shrink-0 items-center gap-3 border-b border-line bg-rail px-3 sm:flex lg:px-5 2xl:gap-5">
      <Link to="/projects" aria-label="All projects" title="All projects" className="flex items-center gap-2.5">
        <Logo className="size-[26px]" />
        <span className="font-wordmark text-[21px] font-extrabold tracking-[0.03em] uppercase max-lg:hidden">stithy</span>
      </Link>
      <ProjectSwitcher />
      <AppTabs current={current} projectId={projectId} busy={busy} groups={groups} hidden={!inProject} />
      {projectId && <BarAssistant projectId={projectId} />}
      <TutorialPill />
      <AgentStatus />
      <button
        type="button"
        aria-label="Search or run a command (Ctrl+K)"
        onClick={onSearch}
        className="flex h-9 items-center gap-2.5 rounded-md border border-line bg-surface px-3 text-subtle hover:text-fg"
      >
        <Search size={15} aria-hidden="true" />
        <span className="max-xl:hidden">Search</span>
        <kbd className="rounded border border-line-strong px-1.5 font-mono text-[11px] max-xl:hidden">⌘K</kbd>
      </button>
      <InboxButton />
      <Link
        to="/marketplace/$category"
        params={{ category: "all" }}
        aria-label="Marketplace"
        title="Marketplace"
        className="flex size-9 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg"
        activeProps={{ className: "!bg-accent-soft !text-[#ffb98a]" }}
        activeOptions={{ includeSearch: false }}
      >
        <Store size={17} strokeWidth={1.8} aria-hidden="true" />
      </Link>
      <AppLink
        app="settings"
        aria-label="Settings"
        title="Settings"
        className="flex size-9 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg"
        activeClassName="!bg-accent-soft !text-[#ffb98a]"
      >
        <Settings size={17} strokeWidth={1.8} aria-hidden="true" />
      </AppLink>
      <UserMenu />
    </header>
  );
}

type Groups = ReturnType<typeof useAgentGroups>;

/** Room for More beside the tabs that fit (its button with its label). */
const MORE_WIDTH = 88;

/**
 * The project's tabs, as many as fit: with their names, else as icons, the rest under More (a
 * project with many plugins' pages would otherwise push search, the marketplace and the account
 * off the bar). Copies no one sees measure the tabs both ways at this screen's size.
 */
function AppTabs({ current, projectId, busy, groups, hidden }: { current: string | null; projectId?: string; busy: number; groups: Groups; hidden: boolean }) {
  const tabs = useApps().filter((entry) => entry.app !== "settings");
  const box = useRef<HTMLDivElement>(null);
  const named = useRef<HTMLDivElement>(null);
  const icons = useRef<HTMLDivElement>(null);
  const [layout, setLayout] = useState({ compact: false, fit: tabs.length });
  const [open, setOpen] = useState(false);
  const more = useRef<HTMLDivElement>(null);
  const names = tabs.map((t) => `${t.app}:${t.label}`).join(" ");

  useLayoutEffect(() => {
    const widths = (row: HTMLDivElement | null) => [...(row?.children ?? [])].map((el) => el.getBoundingClientRect().width + 2);
    const sum = (ws: number[]) => ws.reduce((a, b) => a + b, 0);

    const measure = () => {
      const room = box.current?.clientWidth ?? 0;
      const withNames = widths(named.current);
      const asIcons = widths(icons.current);

      if (sum(withNames) <= room) return setLayout({ compact: false, fit: withNames.length });

      if (sum(asIcons) <= room) return setLayout({ compact: true, fit: asIcons.length });

      let used = MORE_WIDTH;
      let n = 0;

      for (const w of asIcons) {
        if (used + w > room) break;
        used += w;
        n += 1;
      }

      setLayout({ compact: true, fit: n });
    };

    measure();
    const watch = new ResizeObserver(measure);

    if (box.current) watch.observe(box.current);

    return () => watch.disconnect();
  }, [names]);

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !(e.target instanceof Node && more.current?.contains(e.target)) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);

    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);

    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  const tab = ({ app, label, icon: Icon, badge }: (typeof tabs)[number], compact: boolean) => (
    <>
      {compact && <Icon size={16} strokeWidth={1.8} aria-hidden="true" />}
      <span className={compact ? "sr-only" : undefined}>{label}</span>
      {badge && projectId && <PluginBadge view={badge} projectId={projectId} />}
      {app === "sessions" && busy > 0 && (
        <span
          title={`${groups.waiting.length} need you, ${groups.working.length} working`}
          className={clsx(
            "rounded-full px-1.5 font-mono text-[11px] leading-[18px]",
            groups.waiting.length ? "bg-accent-soft text-[#ffb98a]" : "bg-surface-2 text-muted",
          )}
        >
          {busy}
        </span>
      )}
    </>
  );

  const tabClass = "flex h-full shrink-0 items-center gap-2 border-b-2 px-2.5 hover:text-fg lg:px-3.5";
  const shown = tabs.slice(0, layout.fit);
  const rest = tabs.slice(layout.fit);
  const restCurrent = rest.find((t) => t.app === current);

  return (
    <div ref={box} className={clsx("relative flex h-full min-w-0 flex-1", hidden && "invisible")}>
      {[named, icons].map((row, i) => (
        <div key={i} ref={row} aria-hidden="true" inert className="invisible absolute flex h-full w-0 overflow-hidden">
          {tabs.map((entry) => (
            <span key={entry.app} className={clsx(tabClass, "font-semibold")}>
              {tab(entry, i === 1)}
            </span>
          ))}
        </div>
      ))}
      <nav aria-label="Applications" className="flex h-full gap-0.5">
        {shown.map((entry) => (
          <AppLink
            key={entry.app}
            app={entry.app}
            current={entry.app === current}
            title={entry.label}
            className={clsx(tabClass, entry.app === current ? "border-accent font-semibold text-fg" : "border-transparent text-muted")}
          >
            {tab(entry, layout.compact)}
          </AppLink>
        ))}
        {rest.length > 0 && (
          <div ref={more} className="relative h-full">
            <button
              type="button"
              aria-haspopup="menu"
              aria-expanded={open}
              onClick={() => setOpen((v) => !v)}
              className={clsx(tabClass, restCurrent ? "border-accent font-semibold text-fg" : "border-transparent text-muted")}
            >
              {restCurrent?.label ?? "More"}
              <ChevronDown size={14} aria-hidden="true" />
            </button>
            {open && (
              <div role="menu" aria-label="More" className="absolute top-full left-0 z-30 mt-1 flex min-w-52 flex-col rounded-lg border border-line-strong bg-panel p-1 shadow-xl">
                {rest.map(({ app, label, icon: Icon, badge }) => (
                  <AppLink
                    key={app}
                    app={app}
                    current={app === current}
                    onClick={() => setOpen(false)}
                    className={clsx("flex min-h-9 items-center gap-2.5 rounded-md px-2.5 text-left hover:bg-surface-2", app === current ? "font-semibold text-fg" : "text-fg-2")}
                  >
                    <Icon size={16} strokeWidth={1.8} aria-hidden="true" />
                    {label}
                    {badge && projectId && <PluginBadge view={badge} projectId={projectId} />}
                  </AppLink>
                ))}
              </div>
            )}
          </div>
        )}
      </nav>
    </div>
  );
}

/** The board assistant, from every page of the project: beside it where there's room, else on its own page. */
function BarAssistant({ projectId }: { projectId: string }) {
  const wide = useWideScreen();
  const open = useAssistantPanel();

  // Beside a task's own Assistant tab the panel steps aside (see ProjectLayout): not marked open then.
  const aside = useRouterState({
    select: (s) => {
      const leaf = s.matches.at(-1);

      // SAFETY: the task route's search is a TaskSearch, whose `view` is a string when set.
      return leaf?.routeId === "/app/p/$projectId/tasks/$taskId" && (leaf.search as { view?: string }).view === "assistant";
    },
  });

  return <AssistantButton projectId={projectId} inBar open={wide && open && !aside} onOpen={wide ? () => setAssistantPanel(!open) : undefined} />;
}

/**
 * Pages that belong to another app's tab: a task to the board, a session to Agents (unless it is a
 * panel beside the board or a task). The workflow and the project's settings belong to no tab:
 * the settings have their own button lit beside the project, and a lit Board read as "you're on the board".
 */
const appOf = new Map<string, string | null>(Object.entries({ tasks: "board", workflow: null, settings: null }));

function useCurrentApp() {
  const leaf = useRouterState({ select: (s) => s.matches.at(-1)?.routeId ?? "" });
  const behindPanel = usePanelApp();
  const segment = /^\/app\/p\/\$projectId\/([a-z]+)/.exec(leaf)?.[1];
  // A plugin's page is its tab by plugin and view (`views/knowledge/entries`), as useApps names it.
  const params = useParams({ strict: false });

  if (behindPanel) return behindPanel;

  if (!segment) return null;

  if (segment === "views") return params.pluginId && params.viewId ? `views/${params.pluginId}/${params.viewId}` : null;

  return appOf.has(segment) ? (appOf.get(segment) ?? null) : segment;
}
