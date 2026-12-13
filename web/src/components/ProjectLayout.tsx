import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { Link, Outlet, getRouteApi, useMatch, useNavigate, useRouterState } from "@tanstack/react-router";

import { setAssistantPanel, useAssistantPanel } from "../assistantPanel";
import { AssistantView } from "../pages/Assistant";
import { BoardPage } from "../pages/Board";
import { SessionsPage } from "../pages/Sessions";
import { TaskScreen, type TaskPlace } from "../pages/Task";
import { setPanelApp } from "../panelApp";
import { assistantQuery, projectsQuery } from "../queries";
import { PanelOrigin, SidePanel, useHistoryIndex, useWideScreen } from "./SidePanel";

const route = getRouteApi("/app/p/$projectId");

/** Pages that stay visible next to the session panel: the lists, and the task it was opened from. */
const backdrops = {
  "/app/p/$projectId/board": { page: BoardPage, to: "/p/$projectId/board" },
  "/app/p/$projectId/sessions": { page: SessionsPage, to: "/p/$projectId/sessions" },
} as const;

type Backdrop = keyof typeof backdrops | typeof TASK;

const TASK = "/app/p/$projectId/tasks/$taskId";

const isBackdrop = (route: string): route is Backdrop => route in backdrops || route === TASK;

// Tasks are full pages: their story needs the room. The board assistant has
// a panel of its own, beside any page (see below).
const panels = new Map(Object.entries({
  "/app/p/$projectId/sessions/$sessionId": "Session",
}));

const ASSISTANT = "/app/p/$projectId/assistant";

/** The per-project apps, with sessions in a side panel on wide screens. */
export function ProjectLayout() {
  const { projectId } = route.useParams();
  const projects = useQuery(projectsQuery);
  const navigate = useNavigate();

  // On wide screens sessions open in a panel next to the last list page.
  const wide = useWideScreen();
  const leaf = useRouterState({ select: (s) => s.matches.at(-1)?.routeId ?? "" });
  // The task shown, while its page is open: to keep it behind a panel opened from it.
  const taskMatch = useMatch({ from: TASK, shouldThrow: false });
  const lastBackdrop = useRef<Backdrop>("/app/p/$projectId/board");
  const lastTask = useRef<TaskPlace | null>(null);

  if (isBackdrop(leaf)) lastBackdrop.current = leaf;

  if (leaf === TASK && taskMatch) lastTask.current = { projectId, taskId: taskMatch.params.taskId, search: taskMatch.search };
  const panelLabel = wide ? panels.get(leaf) : undefined;
  // Where the panel was opened, so its first page has no back button.
  const index = useHistoryIndex();
  const origin = useRef<number | null>(null);

  if (!panelLabel) origin.current = null;
  else if (origin.current === null || index < origin.current) origin.current = index;
  const task = lastBackdrop.current === TASK ? lastTask.current : null;
  const backdrop = backdrops[lastBackdrop.current === TASK ? "/app/p/$projectId/board" : lastBackdrop.current];
  const Behind = backdrop.page;

  // The top bar keeps marking the page behind the panel.
  const behindApp = panelLabel ? (lastBackdrop.current === "/app/p/$projectId/sessions" ? "sessions" : "board") : null;
  useEffect(() => {
    setPanelApp(behindApp);

    return () => setPanelApp(null);
  }, [behindApp]);

  // On wide screens the board assistant opens beside the page and stays there from page to page.
  const assistantOpen = useAssistantPanel();
  // Not beside a task's own Assistant tab: one conversation in sight, not two side by side.
  const taskAssistant = leaf === TASK && taskMatch?.search.view === "assistant";
  const assistantShown = wide && assistantOpen && !panelLabel && !taskAssistant;
  useEffect(() => {
    if (!wide || leaf !== ASSISTANT) return;
    setAssistantPanel(true);
    void navigate({ to: backdrop.to, params: { projectId }, replace: true });
  }, [wide, leaf, navigate, backdrop.to, projectId]);

  // A workflow change it proposes opens on the editor's canvas, beside the conversation.
  const proposal = useQuery(assistantQuery(projectId)).data?.proposal;
  const seenProposal = useRef<number | null | undefined>(undefined);
  useEffect(() => {
    if (proposal === undefined) return;
    const at = proposal?.created_at ?? null;
    const fresh = seenProposal.current !== undefined && at !== null && at !== seenProposal.current;
    seenProposal.current = at;

    if (!fresh || !wide || !proposal) return;
    void navigate({
      to: "/p/$projectId/workflow",
      params: { projectId },
      search: proposal.new ? {} : { workflow: proposal.workflow_id ?? undefined, proposal: true },
      ignoreBlocker: true,
    });
  }, [proposal, wide, navigate, projectId]);

  const close = () =>
    void (task
      ? navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId: task.taskId }, search: task.search })
      : navigate({ to: backdrop.to, params: { projectId } }));

  // Projects the user is not a member of look the same as ones that don't exist.
  if (projects.isSuccess && !projects.data.some((p) => p.id === projectId)) return <ProjectNotFound />;

  return (
    <div className="flex h-full min-h-0">
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="min-h-0 flex-1 overflow-auto">
          {/* The same element whether or not the panel is open, so the page next to it keeps its state. */}
          {wide && task && (panelLabel || leaf === TASK) ? (
            <TaskScreen key={task.taskId} {...task} />
          ) : wide && (panelLabel || leaf in backdrops) ? (
            <Behind />
          ) : (
            <Outlet />
          )}
        </div>
      </div>
      {assistantShown && (
        <SidePanel label="Board assistant" size="chat" onClose={() => setAssistantPanel(false)}>
          <AssistantView projectId={projectId} />
        </SidePanel>
      )}
      {panelLabel && (
        <SidePanel label={panelLabel} onClose={close}>
          <PanelOrigin value={origin.current}>
            <Outlet />
          </PanelOrigin>
        </SidePanel>
      )}
    </div>
  );
}

function ProjectNotFound() {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
      <p className="text-[15px] font-semibold">Project not found</p>
      <p className="max-w-sm text-subtle">It doesn't exist, or you are not a member. Ask a project owner or an admin to add you.</p>
      <Link to="/projects" className="mt-2 text-accent hover:underline">
        All projects
      </Link>
    </div>
  );
}

