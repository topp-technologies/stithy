import { useEffect, useState } from "react";
import { Link, Outlet, useNavigate, useParams, useRouteContext } from "@tanstack/react-router";
import { Bell, CircleUser, FolderGit2, GraduationCap, LogOut, Menu, Puzzle, Search, Sparkles, Users } from "lucide-react";
import { useQuery } from "@tanstack/react-query";

import { useLogout } from "../auth";
import { getLastProject } from "../lastProject";
import { useLiveEvents } from "../live";
import { AgentStatus, useWaitingTitle } from "./AgentStatus";
import { AppLink } from "./AppLink";
import { useApps } from "./useApps";
import { CommandPalette } from "./CommandPalette";
import { NewTaskDialog } from "./NewTaskDialog";
import { TopBar } from "./TopBar";
import { InboxPopover, inboxQuery, openInbox } from "./Inbox";
import { ConfirmHost } from "./Confirm";
import { TutorialPill, TutorialProvider, tutorialLabel, useTutorial } from "../tutorial/Tour";
import { homeViewsQuery } from "../queries";
import { viewKey } from "../views";

/**
 * Desktop/tablet (≥640px): the top bar.
 * Phone: bottom tab bar with the agent counts, the remaining apps under "More".
 */
export function AppShell() {
  const { session } = useRouteContext({ from: "/app" });
  const logout = useLogout();
  useLiveEvents();
  useWaitingTitle();
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  // Plugins' pages outside projects.
  const homePages = useQuery(homeViewsQuery).data ?? [];
  const unread = useQuery(inboxQuery).data?.unread ?? 0;
  const apps = useApps();
  const params = useParams({ strict: false });
  const projectId = params.projectId ?? getLastProject();
  const [newTask, setNewTask] = useState<string | null>(null);
  const navigate = useNavigate();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() === "k" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        setPaletteOpen((open) => !open);

        return;
      }

      // "c" creates a task, unless typing somewhere or a dialog is open.
      const target = e.target instanceof Element ? e.target : null;
      const typing = target?.closest("input, textarea, select, [contenteditable=true], .xterm, [role=dialog]");

      if (e.key === "c" && !e.metaKey && !e.ctrlKey && !e.altKey && !typing && document.querySelectorAll("[role=dialog]").length === 0) {
        e.preventDefault();
        setNewTask("");
      }
    };

    window.addEventListener("keydown", onKey);

    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <TutorialProvider>
    <div className="group/shell flex h-full flex-col">
      <TopBar onSearch={() => setPaletteOpen(true)} />
      <InboxPopover />
      <ConfirmHost />

      {/* The tutorial's strip, folded at the top of a phone, sits above the page (--tutorial-strip). */}
      <main className="min-h-0 min-w-0 flex-1 overflow-auto pt-(--tutorial-strip,0px)">
        <Outlet />
      </main>

      <nav
        aria-label="Applications"
        // A task's bar of buttons at the bottom (data-bottom-bar) and these tabs stacked took a sixth of
        // a phone's screen: while it is there, the tabs step aside (the task has its back arrow).
        className="flex shrink-0 border-t border-line bg-rail pb-[env(safe-area-inset-bottom)] in-[.keyboard-open]:hidden group-has-[[data-bottom-bar]]/shell:hidden sm:hidden"
      >
        {apps
          .filter((entry) => entry.mobileTab)
          .map(({ app, label, icon: Icon }) => (
            <AppLink
              key={app}
              app={app}
              className="flex min-h-14 flex-1 flex-col items-center justify-center gap-1 text-[10px] text-subtle"
              activeClassName="!text-fg"
            >
              <Icon size={20} strokeWidth={1.8} aria-hidden="true" />
              {label}
            </AppLink>
          ))}
        <button
          type="button"
          aria-label="Search or run a command"
          onClick={() => setPaletteOpen(true)}
          className="flex min-h-14 flex-1 flex-col items-center justify-center gap-1 text-[10px] text-subtle"
        >
          <Search size={20} strokeWidth={1.8} aria-hidden="true" />
          Search
        </button>
        <button
          type="button"
          onClick={() => setMoreOpen(true)}
          aria-description={unread ? `${unread} unread notifications` : undefined}
          className="relative flex min-h-14 flex-1 flex-col items-center justify-center gap-1 text-[10px] text-subtle"
        >
          <Menu size={20} strokeWidth={1.8} aria-hidden="true" />
          More
          {unread > 0 && <span aria-hidden="true" className="absolute top-2.5 right-[calc(50%-16px)] size-2 rounded-full bg-accent" />}
        </button>
        <div className="flex items-center gap-1.5 pr-2">
          <TutorialPill compact />
          <AgentStatus compact />
        </div>
      </nav>

      {moreOpen && (
        <div className="fixed inset-0 z-40 sm:hidden" role="dialog" aria-modal="true" aria-label="More">
          <button
            type="button"
            aria-label="Close"
            className="absolute inset-0 bg-black/60"
            onClick={() => setMoreOpen(false)}
          />
          <div className="absolute inset-x-0 bottom-0 rounded-t-2xl border-t border-line bg-panel p-3 pb-[calc(env(safe-area-inset-bottom)+12px)]">
            <Link
              to="/projects"
              onClick={() => setMoreOpen(false)}
              className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
            >
              <FolderGit2 size={18} aria-hidden="true" /> Projects
            </Link>
            {apps
              .filter((entry) => !entry.mobileTab)
              .map(({ app, label, icon: Icon }) => (
                <AppLink
                  key={app}
                  app={app}
                  onClick={() => setMoreOpen(false)}
                  className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
                >
                  <Icon size={18} aria-hidden="true" /> {label}
                </AppLink>
              ))}
            {params.projectId && (
              <Link
                to="/p/$projectId/assistant"
                params={{ projectId: params.projectId }}
                onClick={() => setMoreOpen(false)}
                className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
              >
                <Sparkles size={18} aria-hidden="true" /> Assistant
              </Link>
            )}
            <button
              type="button"
              onClick={() => {
                setMoreOpen(false);
                openInbox();
              }}
              className="flex min-h-12 w-full items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
            >
              <Bell size={18} aria-hidden="true" /> Notifications
              {unread > 0 && <span className="ml-auto rounded-full bg-accent px-1.5 font-mono text-[11px] text-[#1a0f06]">{unread}</span>}
            </button>
            <Link
              to="/account"
              onClick={() => setMoreOpen(false)}
              className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
            >
              <CircleUser size={18} aria-hidden="true" /> Account
            </Link>
            {homePages.map((v) => (
              <Link
                key={viewKey(v)}
                to="/apps/$pluginId/$viewId"
                params={{ pluginId: v.plugin, viewId: v.view.id }}
                onClick={() => setMoreOpen(false)}
                className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
              >
                <Puzzle size={18} aria-hidden="true" /> {v.view.name}
              </Link>
            ))}
            <TutorialItem onOpen={() => setMoreOpen(false)} />
            {session.user.is_admin && (
              <Link to="/settings/users" onClick={() => setMoreOpen(false)} className="flex min-h-12 items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface">
                <Users size={18} aria-hidden="true" /> Users
              </Link>
            )}
            <button
              type="button"
              onClick={() => logout.mutate()}
              className="flex min-h-12 w-full items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
            >
              <LogOut size={18} aria-hidden="true" /> Log out {session.user.username}
            </button>
          </div>
        </div>
      )}

      <CommandPalette
        open={paletteOpen}
        onOpenChange={setPaletteOpen}
        onLogout={() => logout.mutate()}
        onNewTask={(title) => setNewTask(title)}
      />
      {projectId && (
        <NewTaskDialog
          projectId={projectId}
          open={newTask !== null}
          initialTitle={newTask ?? undefined}
          onClose={() => setNewTask(null)}
          onCreated={(t) => void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId: t.id } })}
        />
      )}
    </div>
    </TutorialProvider>
  );
}

/** The phone's way to the tutorial, as the account menu is on wide screens (the tour's last card points there). */
function TutorialItem({ onOpen }: { onOpen: () => void }) {
  const tutorial = useTutorial();

  if (!tutorial) return null;

  return (
    <button
      type="button"
      onClick={() => {
        onOpen();
        tutorial.start();
      }}
      disabled={tutorial.starting}
      className="flex min-h-12 w-full items-center gap-3 rounded-lg px-3 text-fg-2 hover:bg-surface"
    >
      <GraduationCap size={18} aria-hidden="true" /> {tutorialLabel(tutorial, "Tutorial")}
    </button>
  );
}
