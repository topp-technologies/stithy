import { useQuery } from "@tanstack/react-query";

import type { ApiScope, PluginView, ViewPlace } from "./api";
import { pluginViewsQuery } from "./queries";

/** How a view is named in an address or a kept choice: `lanes/lanes`. */
export const viewKey = (v: PluginView) => `${v.plugin}/${v.view.id}`;

/** The Backlog plugin that comes with Stithy: its page goes beside the Board, and the board's Up next links to it. */
export const BACKLOG = "backlog";

/** The Backlog plugin's page in a project, where it is used: the route's params. */
export function useBacklogPage(projectId: string): { pluginId: string; viewId: string } | undefined {
  const page = usePluginViews(projectId, "page").find((v) => v.plugin === BACKLOG);

  return page && { pluginId: page.plugin, viewId: page.view.id };
}

/** The plugins' views a project shows in one place, by plugin and view name. */
export function usePluginViews(projectId: string | undefined, place: ViewPlace): PluginView[] {
  const views = useQuery({ ...pluginViewsQuery(projectId ?? ""), enabled: !!projectId });

  return (views.data ?? []).filter((v) => v.view.place === place);
}

/** What the board shows: the filters above it, which a plugin's view in its place gets too. */
export interface BoardFilters {
  /** One workflow's id; null: all. */
  workflow: string | null;
  /** A person's id, "nobody" (unassigned) or "" (anyone). */
  person: string;
  /** "": any. */
  label: string;
  query: string;
  /** The ids of the tasks the filters let through. */
  tasks: string[];
}

/** A view of the board: a plugin's, shown in its sealed frame. */
export interface ViewEntry {
  key: string;
  name: string;
  plugin: PluginView;
}

/** The board's home when nothing else was picked: Whose turn, while its plugin is there. */
export const BOARD_HOME = "whose-turn/turn";

/** The ones that come with Stithy first (Whose turn, then Table), then the others by name. */
const firstViews = [BOARD_HOME, "table/table"];

/** The board's views, all of them plugins': whichever are installed and turned on for the project. */
export function useBoardViews(projectId: string): ViewEntry[] {
  const plugins = usePluginViews(projectId, "board");
  const rank = (key: string) => (firstViews.includes(key) ? firstViews.indexOf(key) : firstViews.length);

  return plugins.map((v) => ({ key: viewKey(v), name: v.view.name, plugin: v })).sort((a, b) => rank(a.key) - rank(b.key));
}

/** Each part of the API a view may use: what the allow dialog asks, and the by-line's words. */
export const apiScopes: Record<ApiScope, { title: string; detail: string; words: string }> = {
  "tasks.read": { title: "Read the project's tasks", detail: "The board, the workflows, and each task's description, labels, links, documents, timeline and agents.", words: "reads tasks" },
  "tasks.write": { title: "Change tasks", detail: "Create, edit, move (through the gates, as a move on the board), note, label, link and delete them.", words: "changes tasks" },
  "agents.read": { title: "See agents", detail: "The project's agents: what they work on, their chat and their output.", words: "sees agents" },
  "agents.start": { title: "Start agents", detail: "In the project or on a task, as the person looking; they count toward that person's budget.", words: "starts agents" },
  "agents.drive": { title: "Prompt and stop agents", detail: "Send agents a message, answer their questions and permissions, stop, resume and fork them.", words: "prompts agents" },
  "code.read": { title: "Read code", detail: "The worktrees: their changes, diffs, commits, files and review comments.", words: "reads code" },
  "code.write": { title: "Change worktrees", detail: "Write and resolve review comments, and create and remove worktrees.", words: "changes worktrees" },
  "people.read": { title: "See people", detail: "Who may sign in, with their names and pictures.", words: "sees people" },
  "workflows.propose": { title: "Propose workflow changes", detail: "A change to a workflow, or a new one, waits in the workflow's editor for a person who may change it to apply or discard.", words: "proposes workflow changes" },
};

/** The parts in the order the dialog asks them. */
export const apiScopeOrder: ApiScope[] = ["tasks.read", "tasks.write", "agents.read", "agents.start", "agents.drive", "code.read", "code.write", "people.read", "workflows.propose"];

/** What it may do, as the by-line above it says: "reads tasks, starts agents as you". */
export function accessWords(v: PluginView): string {
  // A write scope says what it changes; its read goes without saying.
  const covered = new Set(v.api.flatMap((s) => (s === "tasks.write" ? ["tasks.read"] : s === "code.write" ? ["code.read"] : s === "agents.start" || s === "agents.drive" ? ["agents.read"] : [])));
  const parts = apiScopeOrder.flatMap((s) => (v.api.includes(s) && !covered.has(s) ? [apiScopes[s].words] : []));

  return parts.length ? `${parts.join(", ")} as you` : "uses nothing of Stithy";
}
