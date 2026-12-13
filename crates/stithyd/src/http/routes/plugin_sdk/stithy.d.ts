// SPDX-License-Identifier: MIT OR Apache-2.0 (Copyright 2026 Thomas Topp)
// Types of Stithy's SDK for plugin views (/plugin-sdk/stithy.js); save it
// beside /plugin-sdk/api.d.ts as api.d.ts.
import type { AppEvent, Task } from "./api";
// The API's own types (Task, Board, AgentSession…) are at /plugin-sdk/api.d.ts:
// stithy.get<Board>(`/projects/${stithy.project}/board`).

/** A part of Stithy's API a view may be allowed. */
export type ApiScope =
  | "tasks.read" | "tasks.write"
  | "agents.read" | "agents.start" | "agents.drive"
  | "code.read" | "code.write"
  | "people.read"
  | "workflows.propose";

/** Where a view is shown. */
export type ViewPlace = "board" | "task" | "task_details" | "page" | "settings" | "project_settings" | "home" | "assistant" | "dialog" | "workflow";

/** What the view hears (`on`): the API's events (`task`, `task_removed`, `session`, `worktree_changed`…, see AppEvent in api.d.ts), and on the board `filters`. */
export type StithyEvent = AppEvent | { type: "filters"; filters: BoardFilters };

/** A refusal or failure: `code` as the API says it (`forbidden`, `not_found`, `plugin`…), `status` its HTTP status. */
export interface StithyError extends Error {
  code: string;
  status: number;
}

/** In the board's place: what the filters above it show (`on("filters")` hears them change). */
export interface BoardFilters {
  /** One workflow's id; null: all. */
  workflow: string | null;
  /** A person's id, "nobody" (unassigned) or "" (anyone). */
  person: string;
  /** "": any. */
  label: string;
  query: string;
  /** The ids of the tasks the filters let through (Stithy's own matching; see `shown`). */
  tasks: string[];
}

export interface StithyView {
  /** The project's id; null on a page outside projects (`home`, `settings`), whose API calls reach what the person may see. */
  readonly project: string | null;
  /** On a task's tab or in its details: the task's id. */
  readonly task: string | null;
  readonly place: ViewPlace;
  /** Its id, as its manifest names it. */
  readonly view: string;
  /**
   * In a workflow's editor (`workflow`): the workflow's id. In a dialog: what
   * it was opened to show. On a page: where in it the person is, as the page's address keeps it
   * (`?at=`), so it can be linked and survives a reload. Set with `setAt`.
   */
  readonly at: string | null;
  /** On the board: its filters as they are now; elsewhere null. */
  readonly filters: BoardFilters | null;
  /** Stithy's address as the person reached it (`https://stithy.example.com`), for addresses a view shows, such as a webhook's. */
  readonly origin: string;
  /** Who is looking: their id (their name and more from `/users` with people.read). */
  readonly person: string | null;
  /** What an admin allowed it. */
  readonly scopes: ApiScope[];
  /** Whether it may use `scope` (a write, start or drive scope reads too). */
  may(scope: ApiScope): boolean;
  /** The page's colours (`bg`, `fg`, `accent`, `line`…); also set as `--stithy-<name>` on the root. */
  readonly theme: Record<string, string>;
  /** In a project: words its plugins' pages lead to (knowledge's "K8"), as a regular expression and the page's path, which takes the words as `?at=`. */
  readonly links: ReadonlyArray<{ pattern: string; page: string }>;
  /** A request to Stithy's API, as the person looking: its path without `/api`, with its query. */
  api<T = unknown>(method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE", path: string, body?: unknown): Promise<T>;
  get<T = unknown>(path: string): Promise<T>;
  post<T = unknown>(path: string, body?: unknown): Promise<T>;
  put<T = unknown>(path: string, body?: unknown): Promise<T>;
  patch<T = unknown>(path: string, body?: unknown): Promise<T>;
  delete<T = unknown>(path: string, body?: unknown): Promise<T>;
  /** Calls the plugin's own WebAssembly (`handle`). */
  plugin<T = unknown>(name: string, args?: unknown): Promise<T>;
  /** Whether the board's filters let `task` through (always, off the board). */
  shown(task: Task | string): boolean;
  /**
   * Asks the person looking to let the plugin act as them when nobody looks
   * (on a timer, on an event), in `scopes` its manifest's `act_as` may ask:
   * Stithy asks in its own dialog. Resolves to what it may do as them now.
   */
  delegate(scopes: ApiScope[]): Promise<ApiScope[]>;
  /** Opens a task of the project on its page. */
  open(task: Task | string): Promise<null>;
  /** Goes to a page of Stithy by its path (`/p/<project>/views/<plugin>/<view>?at=…`). */
  go(path: string): Promise<null>;
  /** Keeps where in the page the person is in its address (`?at=`; null: nothing). */
  setAt(at: string | null): Promise<null>;
  /** Opens Stithy's dialog for starting an agent in the project, with `prompt` written for the person to change. */
  startAgent(prompt: string): Promise<null>;
  /** Opens a plugin's view of the place `dialog` in Stithy's own dialog, with `at` for what it shows and `title` as its heading; resolves once it is closed. */
  dialog(open: { plugin: string; view: string; at?: string | null; title?: string | null }): Promise<null>;
  /** In a dialog: closes it. */
  close(): Promise<null>;
  /**
   * On a page: the buttons in the bar above it, beside its name, drawn as
   * Stithy's own (at most 6; an empty list removes them). Each call replaces
   * the last; `onPress` hears which one was pressed, by its id.
   */
  bar(buttons: BarButton[], onPress: (id: string) => void): Promise<null>;
  /** What it kept under `key` in this browser (`keep`), or null. */
  kept(key: string): string | null;
  /** Keeps a small text in this browser for the plugin's views, such as a choice of the person's (null forgets it); at most 50 keys of 100 characters, 4 KB each. */
  keep(key: string, value: string | null): Promise<null>;
  /** Hears the project's events of `type` (`"*"`: all), as far as it may read them; returns how to stop. */
  on<K extends StithyEvent["type"]>(type: K, listener: (event: Extract<StithyEvent, { type: K }>) => void): () => void;
  on(type: "*", listener: (event: StithyEvent) => void): () => void;
}

/** A button in a page's bar. */
export interface BarButton {
  id: string;
  /** Its words, short (up to 40 characters). */
  label: string;
  /** book, bot, calendar, chart, clock, download, filter, flag, gauge, inbox, library, lightbulb, list, map, play, plus, puzzle, refresh, rocket, search, settings, shield, star, upload, zap. On a phone a button with an icon shows only it (the main one keeps its words). */
  icon?: string;
  /** The page's main button, in Stithy's accent: one per page. */
  primary?: boolean;
  disabled?: boolean;
  /** Said on hover. */
  title?: string;
}

declare global {
  const Stithy: {
    /** Says hello to the page (once) and applies its theme. */
    connect(): Promise<StithyView>;
  };
}

// Stithy's components (/plugin-sdk/components.js, optional): <stithy-markdown>,
// <stithy-status state>, <stithy-empty heading>, <stithy-tabs>,
// <stithy-dialog heading>, <stithy-time at>.
export interface StithyMarkdownElement extends HTMLElement {
  /** The Markdown shown; also its text content. */
  text: string;
}
export interface StithyTabsElement extends HTMLElement {
  /** The chosen tab's button value; a "change" event when it changes. */
  value: string;
}
export interface StithyDialogElement extends HTMLElement {
  open(): void;
  close(): void;
}

declare global {
  const StithyComponents: {
    /** Markdown as Stithy shows it, as HTML (everything escaped first). */
    markdown(source: string): string;
  };
  interface HTMLElementTagNameMap {
    "stithy-markdown": StithyMarkdownElement;
    "stithy-tabs": StithyTabsElement;
    "stithy-dialog": StithyDialogElement;
  }
}
