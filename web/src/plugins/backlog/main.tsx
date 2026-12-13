// Backlog's view, in its plugin's frame: the project's backlog page. What it
// shows and changes is Stithy's (the board, moving and pressing tasks, new
// tasks) through the bridge, as the person looking; when the imports were
// last sorted is kept in this browser (`stithy.keep`).
// Built by vite.views.config.ts with STITHY_VIEWS_OF=backlog.

import "../views.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";

import { api } from "../../api";
import { sessionQuery } from "../../auth";
import type { SessionInfo } from "../../gen/SessionInfo";
import type { UserView } from "../../gen/UserView";
import { connect } from "../frame";
import { BacklogPage } from "./Backlog";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  const stithy = await connect(() => false);
  const projectId = stithy.project ?? "";
  // Who is looking, as the app's own parts ask for them (whose tasks, "me" in the person facet).
  const users = await api<UserView[]>("/users").catch((): UserView[] => []);
  const me = users.find((u) => u.id === stithy.person);

  if (me) {
    const user = { id: me.id, username: me.username, display_name: me.display_name, is_admin: me.is_admin, disabled: me.disabled, service: me.service, created_at: me.created_at };

    const info: SessionInfo = { user, csrf_token: "", runs_as: null };

    qc.setQueryData(sessionQuery.queryKey, info);
  }

  // Tasks moved, created, changed or removed, here or anywhere: the board again.
  const again = () => void qc.invalidateQueries({ queryKey: ["board", projectId] });

  stithy.on("task", again);
  stithy.on("task_removed", again);
  stithy.on("workflow_changed", again);
  stithy.on("imports_changed", again);

  // The app's parts read the project from the route (a button's dialog): one route, the page's.
  const rootRoute = createRootRoute();
  const page = createRoute({ getParentRoute: () => rootRoute, path: "/p/$projectId/backlog", component: () => <BacklogPage projectId={projectId} /> });
  const router = createRouter({ routeTree: rootRoute.addChildren([page]), history: createMemoryHistory({ initialEntries: [`/p/${projectId}/backlog`] }) });

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </StrictMode>,
  );
}

void start();
