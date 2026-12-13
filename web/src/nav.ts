import type { PluginView } from "./api";
import { CodeXml, KanbanSquare, Settings, SquareTerminal, type LucideIcon } from "lucide-react";

export type ProjectApp = "board" | "sessions" | "code";

export interface AppEntry {
  /** A per-project app, the global settings page, or a plugin's page (`views/<plugin>/<view>`). */
  app: ProjectApp | "settings" | (string & {});
  label: string;
  icon: LucideIcon;
  /** Shown in the phone tab bar; the rest live under "More". */
  mobileTab: boolean;
  /** A plugin's page with a count beside its name. */
  badge?: PluginView;
}

export const apps: AppEntry[] = [
  { app: "board", label: "Board", icon: KanbanSquare, mobileTab: true },
  { app: "sessions", label: "Agents", icon: SquareTerminal, mobileTab: true },
  { app: "code", label: "Code", icon: CodeXml, mobileTab: true },
  { app: "settings", label: "Settings", icon: Settings, mobileTab: false },
];

const projectApps: readonly string[] = ["board", "sessions", "code"] satisfies ProjectApp[];

/** One of Stithy's own per-project apps (not a plugin's page). */
export const isProjectApp = (app: string): app is ProjectApp => projectApps.includes(app);

/** The same app in another project; a task or session opens its list there. */
const switchTargets = new Map(Object.entries({
  "/app/p/$projectId/tasks/$taskId": "/p/$projectId/board",
  "/app/p/$projectId/sessions/$sessionId": "/p/$projectId/sessions",
}));

export function samePageIn(leaf: string) {
  const to = switchTargets.get(leaf) ?? leaf.replace(/^\/app/, "");

  return to.startsWith("/p/$projectId/") ? to : "/p/$projectId/board";
}
