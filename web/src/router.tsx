import type { QueryClient } from "@tanstack/react-query";
import { createRootRouteWithContext, createRoute, createRouter, Outlet, redirect } from "@tanstack/react-router";

import { sessionQuery as authSessionQuery } from "./auth";
import { AppShell } from "./components/AppShell";
import { ProjectLayout } from "./components/ProjectLayout";
import { getLastProject, setLastProject } from "./lastProject";
import { AssistantPage } from "./pages/Assistant";
import { BoardPage } from "./pages/Board";
import { LoginPage } from "./pages/Login";
import { NotFoundPage } from "./pages/NotFound";
import { CodePage, type CodeView } from "./pages/Code";
import { PluginPage } from "./pages/PluginPage";
import { PluginHomePage } from "./pages/PluginHomePage";
import { PluginSettingsView } from "./pages/PluginSettingsView";
import { ProjectSettingsPage } from "./pages/ProjectSettings";
import { ProjectsPage } from "./pages/Projects";
import { SessionPage } from "./pages/Session";
import { PluginDevelopPage, PluginDevelopSessionPage } from "./pages/PluginDevelop";
import { SessionsPage } from "./pages/Sessions";
import { AgentSettingsPage, NotificationSettingsPage, PluginSettingsPage, SettingsPage, SystemSettingsPage } from "./pages/Settings";
import { MarketplacePage, MarketplacePluginPage, marketplaceCategories } from "./pages/Marketplace";
import { AccountPage } from "./pages/Account";
import { TaskPage } from "./pages/Task";
import { TaskTerminalPage } from "./pages/TaskTerminal";
import { WorkflowPage } from "./pages/WorkflowPage";
import { flowKindsQuery, harnessCatalogQuery, projectsQuery } from "./queries";
import { defined, flag, oneOf, type RawFields, text } from "./parse";
import { UsersPage } from "./team/Users";
import { PluginAuditPage, PluginPolicyPage } from "./team/PluginPolicy";
import { ItemLibraryPage, itemLibrarySearch } from "./team/ItemLibrary";

interface RouterContext {
  queryClient: QueryClient;
}

const rootRoute = createRootRouteWithContext<RouterContext>()({
  component: Outlet,
});

const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  validateSearch: (search: RawFields) => defined({ next: text(search.next) }),
  beforeLoad: async ({ context }) => {
    if (await context.queryClient.ensureQueryData(authSessionQuery)) throw redirect({ to: "/" });
  },
  component: LoginPage,
});

/** Everything behind the login. */
const appRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "app",
  beforeLoad: async ({ context, location }) => {
    const session = await context.queryClient.ensureQueryData(authSessionQuery);

    if (!session) throw redirect({ to: "/login", search: { next: location.href } });

    // Names, modes and options of the harnesses, and the kinds of node the editors offer, which pages show without waiting.
    await Promise.all([context.queryClient.ensureQueryData(harnessCatalogQuery), context.queryClient.ensureQueryData(flowKindsQuery)]);

    return { session };
  },
  component: AppShell,
  notFoundComponent: NotFoundPage,
});

const indexRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/",
  beforeLoad: async ({ context }) => {
    const projects = await context.queryClient.ensureQueryData(projectsQuery);
    const last = getLastProject();
    const target = projects.find((p) => p.id === last) ?? projects[0];

    if (target) throw redirect({ to: "/p/$projectId/board", params: { projectId: target.id } });
    throw redirect({ to: "/projects" });
  },
});

const projectsRoute = createRoute({ getParentRoute: () => appRoute, path: "/projects", component: ProjectsPage });

/** Where the sections of the one settings page went, for links from before (e-mails, bookmarks). */
const settingsMoved = {
  account: { to: "/account" },
  notifications: { to: "/settings/notifications" },
  agents: { to: "/settings/agents" },
  profiles: { to: "/settings/agents", hash: "profiles" },
  models: { to: "/settings/agents", hash: "models" },
  prices: { to: "/settings/agents", hash: "prices" },
  harnesses: { to: "/settings/system", hash: "harnesses" },
  system: { to: "/settings/system" },
} as const;

const settingsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/settings",
  beforeLoad: ({ location }) => {
    const moved = Object.entries(settingsMoved).find(([section]) => section === location.hash)?.[1];

    if (moved) throw redirect({ ...moved, replace: true });
  },
  component: SettingsPage,
});

const notificationSettingsRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/notifications", component: NotificationSettingsPage });
const agentSettingsRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/agents", component: AgentSettingsPage });
const systemSettingsRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/system", component: SystemSettingsPage });
const pluginSettingsRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/plugins", component: PluginSettingsPage });
const usersRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/users", component: UsersPage });
const pluginPolicyRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/plugins/policy", component: PluginPolicyPage });
const pluginAuditRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/plugins/audit", component: PluginAuditPage });
const itemLibraryRoute = createRoute({ getParentRoute: () => appRoute, path: "/library/items", validateSearch: itemLibrarySearch, component: ItemLibraryPage });
const pluginSettingsViewRoute = createRoute({ getParentRoute: () => appRoute, path: "/settings/plugins/$pluginId/$viewId", component: PluginSettingsView });

// The marketplace: `back`/`backLabel` lead back to where it was opened from (a workflow's editor).
function marketplaceSearch(search: RawFields) {
  return defined({ q: text(search.q), from: text(search.from), back: text(search.back), backLabel: text(search.backLabel) });
}

function MarketplaceRoute() {
  const { category } = marketplaceCategoryRoute.useParams();
  const { q, from, back, backLabel } = marketplaceCategoryRoute.useSearch();
  const known = marketplaceCategories.find((c) => c === category);

  // Another: a category a plugin adds (`automations.automation`).
  return <MarketplacePage category={known ?? "all"} pluginCategory={known ? undefined : category} q={q ?? ""} from={from} back={back} backLabel={backLabel} />;
}

function MarketplacePluginRoute() {
  const { catalog, pluginId } = marketplacePluginRoute.useParams();
  const { allow } = marketplacePluginRoute.useSearch();

  return <MarketplacePluginPage catalog={catalog} pluginId={pluginId} allow={allow ?? false} />;
}

const marketplaceRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/marketplace",
  beforeLoad: () => {
    throw redirect({ to: "/marketplace/$category", params: { category: "all" } });
  },
});

const marketplaceCategoryRoute = createRoute({ getParentRoute: () => appRoute, path: "/marketplace/$category", validateSearch: marketplaceSearch, component: MarketplaceRoute });

// A plugin's page: `catalog` is the one offering it, `file` for an uploaded one; `allow` opens what it asks.
const marketplacePluginRoute = createRoute({ getParentRoute: () => appRoute, path: "/marketplace/plugin/$catalog/$pluginId", validateSearch: (search: RawFields) => defined({ allow: flag(search.allow) || undefined }), component: MarketplacePluginRoute });

// A collection's plugin in development: its sessions, and one of them.
const pluginDevelopRoute = createRoute({ getParentRoute: () => appRoute, path: "/marketplace/develop/$collection/$plugin", component: PluginDevelopPage });
const pluginDevelopSessionRoute = createRoute({ getParentRoute: () => appRoute, path: "/marketplace/develop/$collection/$plugin/sessions/$sessionId", component: PluginDevelopSessionPage });

const accountRoute = createRoute({ getParentRoute: () => appRoute, path: "/account", component: AccountPage });
const pluginHomeRoute = createRoute({ getParentRoute: () => appRoute, path: "/apps/$pluginId/$viewId", component: PluginHomePage });

const projectRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/p/$projectId",
  beforeLoad: ({ params }) => setLastProject(params.projectId),
  component: ProjectLayout,
});

const projectIndexRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/",
  beforeLoad: ({ params }) => {
    throw redirect({ to: "/p/$projectId/board", params });
  },
});

const sessionsRoute = createRoute({ getParentRoute: () => projectRoute, path: "/sessions", component: SessionsPage });

const sessionRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/sessions/$sessionId",
  // `agent` opens that sub-agent's conversation in the side panel.
  validateSearch: (search: RawFields) => defined({ agent: text(search.agent), view: oneOf(search.view, ["terminal"]) }),
  component: SessionPage,
});

/** `workflow`: show only that workflow's tasks; by default the workflows chosen last. */
const boardRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/board",
  validateSearch: (search: RawFields) => defined({ workflow: text(search.workflow) }),
  component: BoardPage,
});


const assistantRoute = createRoute({ getParentRoute: () => projectRoute, path: "/assistant", component: AssistantPage });

/** `at`: a story entry shown in the middle; `view`: what the middle shows otherwise. */
export type TaskView = "overview" | "changes" | "outputs" | "assistant" | "timeline" | "details" | `plugin:${string}`;

const taskViews: readonly TaskView[] = ["overview", "changes", "outputs", "assistant", "timeline", "details"];

/** A plugin's task tab, `plugin:<plugin>/<view>`, else undefined. */
const pluginTab = (value: string | undefined): TaskView | undefined => (value?.startsWith("plugin:") ? `plugin:${value.slice("plugin:".length)}` : undefined);

const taskRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/tasks/$taskId",
  validateSearch: (search: RawFields) => defined({ at: text(search.at), view: oneOf(search.view, taskViews) ?? pluginTab(text(search.view)) }),
  component: TaskPage,
});

const taskTerminalRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/tasks/$taskId/terminals/$terminalId",
  component: TaskTerminalPage,
});

const codeViews: readonly CodeView[] = ["changes", "files"];

/** `worktree`: which one (by default the first with comments or changes); `path`: the file to open; `view`: Changes by default. */
const codeRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/code",
  validateSearch: (search: RawFields) =>
    defined({ worktree: text(search.worktree), path: text(search.path), view: oneOf(search.view, codeViews) }),
  component: CodePage,
});

const pluginPageRoute = createRoute({ getParentRoute: () => projectRoute, path: "/views/$pluginId/$viewId", validateSearch: (search: RawFields) => defined({ at: text(search.at) }), component: PluginPage });

const workflowRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/workflow",
  component: WorkflowPage,
  // `panel`: open with a plugin's panel beside the canvas (`<plugin>/<view>`, as
  // Workflow health's page links it); `workflow`: which one to edit;
  // `proposal`: with the assistant's proposed change loaded, to change and apply.
  validateSearch: (search: RawFields) =>
    defined({
      panel: text(search.panel),
      workflow: text(search.workflow),
      proposal: flag(search.proposal) || undefined,
    }),
});

const projectSettingsRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: "/settings",
  component: ProjectSettingsPage,
});

const projectChildren = [
  projectIndexRoute,
  sessionsRoute,
  sessionRoute,
  boardRoute,
  taskRoute,
  taskTerminalRoute,
  assistantRoute,
  workflowRoute,
  projectSettingsRoute,
  codeRoute,
  pluginPageRoute,
] as const;

const appChildren = [
  indexRoute,
  projectsRoute,
  settingsRoute,
  notificationSettingsRoute,
  agentSettingsRoute,
  systemSettingsRoute,
  pluginSettingsRoute,
  pluginSettingsViewRoute,
  usersRoute,
  pluginPolicyRoute,
  pluginAuditRoute,
  itemLibraryRoute,
  marketplaceRoute,
  marketplaceCategoryRoute,
  marketplacePluginRoute,
  pluginDevelopRoute,
  pluginDevelopSessionRoute,
  accountRoute,
  pluginHomeRoute,
  projectRoute.addChildren(projectChildren),
] as const;

const appTree = appRoute.addChildren(appChildren);

const routeTree = rootRoute.addChildren([loginRoute, appTree]);

export function createAppRouter(queryClient: QueryClient) {
  return createRouter({ routeTree, context: { queryClient }, defaultPreload: "intent", defaultNotFoundComponent: NotFoundPage });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
