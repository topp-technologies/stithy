// A board view built from Stithy's own web code (Whose turn, Table): it runs
// in its plugin's frame on the board, reads the board and the filters above
// it through the bridge, and opens what it links to in Stithy itself.

import "./views.css";
import { StrictMode, useEffect, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";

import type { Board, Task } from "../api";
import { api } from "../api";
import { sessionQuery } from "../auth";
import type { SessionInfo } from "../gen/SessionInfo";
import type { UserView } from "../gen/UserView";
import { boardQuery } from "../queries";
import type { BoardFilters } from "../views";
import { connect, type Bridge } from "./frame";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

/** The view itself: the board, and which of its tasks the filters let through. */
type Render = (props: { projectId: string; board: Board; shown: (t: Task) => boolean }) => ReactNode;

/** The board with the filters as they are now, kept up to date. */
function View({ stithy, projectId, render }: { stithy: Bridge; projectId: string; render: Render }) {
  const board = useQuery(boardQuery(projectId));
  const [filters, setFilters] = useState<BoardFilters | null>(stithy.filters);

  useEffect(() => stithy.on("filters", (e) => setFilters(e.filters ?? null)), [stithy]);

  if (board.error) return <p className="p-4 text-[13.5px] text-danger">{board.error.message}</p>;

  if (!board.data) return null;

  const tasks = filters ? new Set(filters.tasks) : null;

  // As tall as its frame, which the board sizes: the view scrolls inside, as it did on the board itself.
  return <div className="flex h-dvh flex-col">{render({ projectId, board: board.data, shown: (t) => !tasks || tasks.has(t.id) })}</div>;
}

/** Connects and shows the view; a link to anywhere else opens there, in Stithy. */
export async function startBoardView(render: Render) {
  const root = document.getElementById("root");

  if (!root) return;

  const stithy = await connect(() => false);
  const projectId = stithy.project ?? "";
  // Who is looking, as the app's own parts ask for them (whose turn it is, "me").
  const users = await api<UserView[]>("/users").catch((): UserView[] => []);
  const me = users.find((u) => u.id === stithy.person);

  if (me) {
    const user = { id: me.id, username: me.username, display_name: me.display_name, is_admin: me.is_admin, disabled: me.disabled, service: me.service, created_at: me.created_at };
    const info: SessionInfo = { user, csrf_token: "", runs_as: null };

    qc.setQueryData(sessionQuery.queryKey, info);
  }

  // Tasks moved, created, changed or removed, agents that came and went: the board and the agents again.
  const again = () => void qc.invalidateQueries({ queryKey: ["board", projectId] });
  const agents = () => void qc.invalidateQueries({ queryKey: ["sessions", projectId] });

  for (const type of ["task", "task_removed", "workflow_changed", "imports_changed"]) stithy.on(type, again);

  for (const type of ["session", "session_removed"]) stithy.on(type, agents);

  // One route, the board's: the app's parts link to its pages, which open in Stithy.
  const home = `/p/${projectId}/board`;
  const rootRoute = createRootRoute();
  const page = createRoute({ getParentRoute: () => rootRoute, path: "/p/$projectId/board", component: () => <View stithy={stithy} projectId={projectId} render={render} /> });
  const elsewhere = createRoute({ getParentRoute: () => rootRoute, path: "$", component: () => null });
  const router = createRouter({ routeTree: rootRoute.addChildren([page, elsewhere]), history: createMemoryHistory({ initialEntries: [home] }) });

  router.history.subscribe(() => {
    const { pathname, search } = router.history.location;

    if (pathname === home) return;

    void stithy.go(pathname + search);
    router.history.replace(home);
  });

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </StrictMode>,
  );
}
