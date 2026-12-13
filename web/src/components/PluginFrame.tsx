import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { useNavigate } from "@tanstack/react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { ApiError, api, type ApiScope, type Delegation, type PluginView, type ServerEvent } from "../api";
import { sessionQuery } from "../auth";
import { onServerEvent } from "../live";
import { bool, fields, frameCall, list, num, parseJson, text, texts, type Raw } from "../parse";
import { apiScopeOrder, apiScopes, usePluginViews, type BoardFilters } from "../views";
import { ask } from "./Confirm";
import { Dialog } from "./Dialog";
import { PluginAbout } from "./PluginAbout";
import { NewSessionDialog } from "./NewSessionDialog";
import { Button, ErrorText } from "./ui";
import { useDevelopPlugin } from "../queries";

/**
 * A view asks the person to let its plugin act as them when nobody looks
 * (`delegate`): Stithy asks, in its own dialog, for what the plugin may ask
 * and they haven't given yet. Resolves to what it may do as them now.
 */
async function askDelegation(view: PluginView, wanted: string[]): Promise<ApiScope[]> {
  const given = (await api<Delegation[]>("/plugin-delegations")).find((d) => d.plugin === view.plugin);

  if (!given) throw new ApiError(403, "denied", `${view.plugin_name} wasn't allowed to ask to act as people`);

  const more = apiScopeOrder.filter((s) => wanted.includes(s) && given.may_ask.includes(s) && !given.scopes.includes(s));

  if (more.length === 0) return given.scopes;

  const yes = await ask({
    title: `Let ${view.plugin_name} act as you?`,
    text: `When nobody is looking (on a schedule, when something happens) it may then, as you: ${more.map((s) => apiScopes[s].title.toLowerCase()).join("; ")}. Never more than you could yourself. You can take it back under Settings → Account.`,
    confirm: "Let it",
  });

  if (!yes) return given.scopes;

  return api<ApiScope[]>(`/plugins/${encodeURIComponent(view.plugin)}/delegation`, { method: "PUT", body: { scopes: [...given.scopes, ...more] } });
}

/** How long a view has to say something before it counts as not loaded. */
const QUIET_MS = 10_000;

/** What a plugin's views keep in this browser (`keep`): under one key per plugin, its keys and texts. */
const keptKey = (plugin: string) => `stithy.plugin-kept.${plugin}`;

function keptOf(plugin: string): Map<string, string> {
  try {
    const parsed = parseJson(localStorage.getItem(keptKey(plugin)) ?? "{}");

    return new Map(Object.entries(fields(parsed) ?? {}).flatMap(([k, v]): [string, string][] => {
      const t = text(v);

      return t === undefined ? [] : [[k, t]];
    }));
  } catch {
    return new Map();
  }
}

/** Keeps (or forgets, with null) a text of a plugin's: at most 50 keys of 100 characters, 4 KB each. */
function keep(plugin: string, key: string, value: string | null): string | null {
  if (key.length === 0 || key.length > 100) return "a key is 1 to 100 characters";

  if (value !== null && value.length > 4096) return "a kept text is at most 4 KB";

  const kept = keptOf(plugin);

  if (value === null) kept.delete(key);
  else if (kept.size >= 50 && !kept.has(key)) return "a plugin keeps at most 50 texts";
  else kept.set(key, value);

  try {
    localStorage.setItem(keptKey(plugin), JSON.stringify(Object.fromEntries(kept)));
  } catch {
    // This browser keeps nothing: the view goes on without it.
  }

  return null;
}

/** The colours a view is given to look like the page around it: `bg`, `fg`, `accent`… */
const THEME = ["bg", "panel", "surface", "surface-2", "line", "line-strong", "fg", "fg-2", "muted", "subtle", "accent", "accent-soft", "on-accent", "waiting", "working", "danger"];

function theme(): Record<string, string> {
  const css = getComputedStyle(document.documentElement);

  return Object.fromEntries(THEME.map((name) => [name, css.getPropertyValue(`--color-${name}`).trim()]));
}

/** The project an event is about and the scope a view needs to hear it; none: views don't. */
function eventScope(event: ServerEvent): { project: string; scope: ApiScope } | undefined {
  switch (event.type) {
    case "task":
      return { project: event.task.project_id, scope: "tasks.read" };
    case "task_removed":
    case "task_activity":
    case "task_document":
    case "task_rounds":
    case "task_pr_comments":
    case "workflow_changed":
      return { project: event.project_id, scope: "tasks.read" };
    case "session":
      return { project: event.session.project_id, scope: "agents.read" };
    case "session_usage":
    case "session_removed":
    case "subrun":
    case "usage_recorded":
      return { project: event.project_id, scope: "agents.read" };
    case "worktrees_changed":
    case "worktree_changed":
    case "review_comments_changed":
      return { project: event.project_id, scope: "code.read" };
    default:
      return undefined;
  }
}

/** A button a plugin's page puts into the bar above it (`stithy.bar`); pressing it tells the page. */
export interface BarButton {
  id: string;
  label: string;
  /** An icon by name (BAR_ICONS); none: the label alone. */
  icon?: string;
  /** Stithy's main button look (one per page). */
  primary: boolean;
  disabled: boolean;
  /** Said on hover, and to screen readers beside the label. */
  title?: string;
}

/** The buttons as a view sent them: at most 6, each with an id and a label. */
function barButtons(value: Raw): { buttons: BarButton[] } | { problem: string } {
  const items = list(value);

  if (!items) return { problem: "bar needs a list of buttons" };

  if (items.length > 6) return { problem: "a bar has at most 6 buttons" };

  const out: BarButton[] = [];

  for (const item of items) {
    const f = fields(item);
    const id = text(f?.id);
    const label = text(f?.label);

    if (!f || !id || !label) return { problem: "each button needs an id and a label" };

    out.push({ id, label: label.slice(0, 40), icon: text(f.icon), primary: bool(f.primary) ?? false, disabled: bool(f.disabled) ?? false, title: text(f.title) });
  }

  return { buttons: out };
}

/** Whether a grant covers `scope` (a write, start or drive scope reads too). */
function covers(granted: ApiScope[], scope: ApiScope): boolean {
  const area = scope.split(".")[0];

  return granted.includes(scope) || (scope.endsWith(".read") && granted.some((g) => g.startsWith(`${area}.`)));
}

/**
 * A plugin's view in a sealed frame (its own opaque origin: no cookies, no
 * page, no network). It talks to the page with postMessage; the page makes
 * its calls through `/api/plugins/<id>/bridge`, as the viewer and within
 * what the plugin was allowed.
 */
export function PluginFrame({
  view,
  projectId,
  taskId,
  filters,
  at,
  onAt,
  fit = false,
  onBack,
  backLabel = "Back to the board",
  onClose,
  onBar,
  onHeight,
  className,
}: {
  view: PluginView;
  /** None: the plugin's settings page. */ projectId?: string;
  taskId?: string;
  filters?: BoardFilters;
  /** On a page: where in it the person is, as the address keeps it. */
  at?: string;
  onAt?: (at: string | null) => void;
  /** As tall as what it shows (a task's tab, a project's settings), not as tall as the space it is given. */
  fit?: boolean;
  onBack?: () => void;
  backLabel?: string;
  /** In Stithy's dialog: what closes it (the view's `close`). */
  onClose?: () => void;
  /** On a page: the buttons it puts into the bar above it, and how to tell it one was pressed. */
  onBar?: (buttons: BarButton[], press: (id: string) => void) => void;
  /** With `fit`: how tall it says it is (a task's details section is hidden at 0). */
  onHeight?: (height: number) => void;
  className?: string;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const onCloseNow = useRef(onClose);
  onCloseNow.current = onClose;
  const onBarNow = useRef(onBar);
  onBarNow.current = onBar;
  // Views of the place "dialog" it may open (any plugin's), and the one open.
  const dialogViews = useRef<PluginView[]>([]);
  dialogViews.current = usePluginViews(projectId, "dialog");
  const [opened, setOpened] = useState<{ view: PluginView; at: string | null; title: string; done: () => void } | null>(null);
  const atNow = useRef(at);
  atNow.current = at;
  // Words the project's plugin pages lead to, for the view's own texts.
  const pages = usePluginViews(projectId, "page");
  const links = useRef<{ pattern: string; page: string }[]>([]);
  links.current = projectId ? pages.flatMap((v) => (v.view.links ? [{ pattern: v.view.links, page: `/p/${projectId}/views/${v.plugin}/${v.view.id}` }] : [])) : [];
  const onAtNow = useRef(onAt);
  onAtNow.current = onAt;
  const [height, setHeight] = useState<number | null>(null);
  const onHeightNow = useRef(onHeight);
  onHeightNow.current = onHeight;

  useEffect(() => {
    if (height !== null) onHeightNow.current?.(height);
  }, [height]);
  // An agent it asks to start, with its prompt, in Stithy's own dialog.
  const [starting, setStarting] = useState<string | null>(null);
  const navigate = useNavigate();
  const me = useRef<string | null>(null);
  me.current = useQuery(sessionQuery).data?.user.id ?? null;
  // In the board's place: the board's filters, as they are when it asks.
  const filtersNow = useRef(filters);
  filtersNow.current = filters;
  const [attempt, setAttempt] = useState(0);
  const [heard, setHeard] = useState(false);
  const [quiet, setQuiet] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  // The events it asked to hear (`subscribe`); none until then.
  const [listening, setListening] = useState(false);

  // Not a word in time: it didn't load.
  useEffect(() => {
    setHeard(false);
    setQuiet(false);
    setListening(false);
    // A reloaded view sets its buttons again.
    onBarNow.current?.([], () => {});
    const timer = window.setTimeout(() => setQuiet(true), QUIET_MS);

    return () => window.clearTimeout(timer);
  }, [attempt]);

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const win = frame.current?.contentWindow;

      // Only its own frame, still on its sealed page (a frame that went elsewhere has a real origin).
      if (!win || event.source !== win || event.origin !== "null") return;

      const call = frameCall(event.data);

      if (!call) return;

      setHeard(true);
      setQuiet(false);
      const answer = (reply: { result: unknown } | { error: { code: string; message: string; status?: number } }) => win.postMessage({ stithy: 1, id: call.id, ...reply }, "*");

      if (call.call === "hello") {
        answer({ result: { project: projectId ?? null, task: taskId ?? null, place: view.view.place, view: view.view.id, origin: window.location.origin, person: me.current, kept: Object.fromEntries(keptOf(view.plugin)), links: links.current, at: atNow.current ?? null, fit, api: view.api, theme: theme(), filters: filtersNow.current ?? null } });

        return;
      }

      if (call.call === "subscribe") {
        setListening(true);
        answer({ result: null });

        return;
      }

      const fail = (e: Error) => answer({ error: { code: e instanceof ApiError ? e.code : "error", message: e.message, status: e instanceof ApiError ? e.status : 0 } });

      if (call.call === "open") {
        // A task of its project, on its page: the view can't navigate the page itself.
        const task = text(call.fields.task);

        if (!projectId || !task) {
          answer({ error: { code: "invalid", message: projectId ? "open needs a task" : "a settings page has no project's tasks" } });

          return;
        }

        void navigate({ to: "/p/$projectId/tasks/$taskId", params: { projectId, taskId: task } });
        answer({ result: null });

        return;
      }

      if (call.call === "keep") {
        const key = text(call.fields.key) ?? "";
        const value = call.fields.value === null ? null : text(call.fields.value);
        const problem = value === undefined ? "a kept value is a text" : keep(view.plugin, key, value);

        answer(problem ? { error: { code: "invalid", message: problem } } : { result: null });

        return;
      }

      if (call.call === "resize") {
        const h = num(call.fields.height);

        // A task's details section may show nothing (0): it is hidden then.
        if (h !== undefined) setHeight(Math.min(Math.max(h, view.view.place === "task_details" ? 0 : 64), 20_000));
        answer({ result: null });

        return;
      }

      if (call.call === "go") {
        // Only Stithy's own pages, by path.
        const path = text(call.fields.path);

        if (!path?.startsWith("/") || path.startsWith("//")) {
          answer({ error: { code: "invalid", message: "go needs a path of Stithy, like /p/<project>/board" } });

          return;
        }

        void navigate({ href: path });
        answer({ result: null });

        return;
      }

      if (call.call === "at") {
        onAtNow.current?.(text(call.fields.at) ?? null);
        answer({ result: null });

        return;
      }

      if (call.call === "dialog") {
        const plugin = text(call.fields.plugin);
        const id = text(call.fields.view);
        const shown = dialogViews.current.find((v) => v.plugin === plugin && v.view.id === id);

        if (!projectId || !shown) {
          answer({ error: { code: "not_found", message: `no dialog “${plugin ?? ""}/${id ?? ""}” in this project` } });

          return;
        }

        setOpened({ view: shown, at: text(call.fields.at) ?? null, title: text(call.fields.title) ?? shown.view.name, done: () => answer({ result: null }) });

        return;
      }

      if (call.call === "close") {
        const close = onCloseNow.current;

        if (!close) {
          answer({ error: { code: "invalid", message: "it isn't in a dialog" } });

          return;
        }

        answer({ result: null });
        close();

        return;
      }

      if (call.call === "bar") {
        const set = onBarNow.current;
        const bar = barButtons(call.fields.buttons);

        if (!set || "problem" in bar) {
          answer({ error: { code: "invalid", message: !set ? "only a page has a bar" : "problem" in bar ? bar.problem : "" } });

          return;
        }

        set(bar.buttons, (id) => win.postMessage({ stithy: 1, event: { type: "bar", id } }, "*"));
        answer({ result: null });

        return;
      }

      if (call.call === "start_agent") {
        if (!projectId) {
          answer({ error: { code: "invalid", message: "an agent starts in a project" } });

          return;
        }

        setStarting(text(call.fields.prompt) ?? "");
        answer({ result: null });

        return;
      }

      if (call.call === "delegate") {
        askDelegation(view, texts(call.fields.scopes)).then((result) => answer({ result }), fail);

        return;
      }

      if (call.call === "plugin") {
        // Its own WebAssembly answers; what it says went wrong is the view's to show.
        api(`/plugins/${view.plugin}/call`, { method: "POST", body: { project: projectId, task: taskId, view: view.view.id, name: text(call.fields.name) ?? "", args: call.fields.args ?? null } }).then((result) => answer({ result }), fail);

        return;
      }

      if (call.call !== "api") {
        answer({ error: { code: "invalid", message: `there is no call “${call.call}”` } });

        return;
      }

      // Outside a project (a page in the menu, a settings page): what the person may see.
      const bridged = { project: projectId, method: text(call.fields.method) ?? "GET", path: text(call.fields.path) ?? "", body: call.fields.body };

      api(`/plugins/${view.plugin}/bridge`, { method: "POST", body: bridged }).then(
        (result) => {
          setRefused(null);
          answer({ result });
        },
        (e: Error) => {
          setRefused(e.message);
          fail(e);
        },
      );
    };

    window.addEventListener("message", onMessage);

    return () => window.removeEventListener("message", onMessage);
  }, [projectId, taskId, view, navigate, fit]);

  // What happens in the project, as far as it may see: a task moved, an agent asks.
  useEffect(() => {
    if (!listening) return;

    return onServerEvent((event) => {
      // Its own plugin telling its views something changed.
      if (event.type === "plugin_changed") {
        if (event.plugin === view.plugin && (!event.project_id || event.project_id === projectId)) frame.current?.contentWindow?.postMessage({ stithy: 1, event }, "*");

        return;
      }

      const about = eventScope(event);

      if (about && about.project === projectId && covers(view.api, about.scope)) frame.current?.contentWindow?.postMessage({ stithy: 1, event }, "*");
    });
  }, [listening, projectId, view.api]);

  // A working copy opens again when its files change, and its manifest may have.
  const devWorktree = view.dev?.worktree_id;
  const qc = useQueryClient();

  useEffect(() => {
    if (!devWorktree) return;

    return onServerEvent((event) => {
      if (event.type !== "worktree_changed" || event.worktree_id !== devWorktree) return;

      setAttempt((n) => n + 1);
      void qc.invalidateQueries({ queryKey: ["plugins", "views"] });
    });
  }, [devWorktree, qc]);

  // The board's filters changed: it may show what they leave.
  const filterWords = filters && JSON.stringify(filters);

  useEffect(() => {
    if (listening && filterWords) frame.current?.contentWindow?.postMessage({ stithy: 1, event: { type: "filters", filters: filtersNow.current } }, "*");
  }, [listening, filterWords]);

  const entry = view.view.entry ?? "index.html";
  const src = view.dev ? `/plugins/${view.plugin}/dev/${view.dev.token}/${entry}` : `/plugins/${view.plugin}/view/${entry}`;

  return (
    <div className={clsx("flex min-h-0 flex-col gap-2", className)}>
      {view.dev && <DevMark view={view} collection={view.dev.collection_id} />}
      {quiet && !heard ? (
        <div role="alert" className="flex min-h-64 flex-1 flex-col items-start justify-center gap-2.5 rounded-xl border border-dashed border-[#6a3a34] bg-[#1f1414] p-6">
          <b className="text-[15px]">{view.plugin_name}&apos;s {view.view.name} didn&apos;t load</b>
          <span className="text-[13px] text-[#ffb3ab]">It said nothing for {QUIET_MS / 1000} seconds after opening. The rest of Stithy works as before.</span>
          <div className="flex flex-wrap gap-2">
            <Button variant="primary" onClick={() => setAttempt((n) => n + 1)}>
              Try again
            </Button>
            {onBack && <Button onClick={onBack}>{backLabel}</Button>}
          </div>
        </div>
      ) : (
        <iframe
          key={attempt}
          ref={frame}
          src={src}
          sandbox="allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox"
          title={`${view.view.name}, a view of ${view.plugin_name}`}
          style={fit && height !== null ? { height } : view.view.place === "task_details" ? { height: 0 } : undefined}
          className={clsx("w-full", view.view.place === "task_details" ? "block" : fit ? "min-h-16" : "min-h-64 flex-1")}
        />
      )}
      {opened && projectId && (
        <Dialog
          open
          onClose={() => {
            opened.done();
            setOpened(null);
          }}
          title={opened.title}
          headerActions={<PluginAbout view={opened.view} />}
          wide
        >
          <PluginFrame
            view={opened.view}
            projectId={projectId}
            at={opened.at ?? undefined}
            fit
            onClose={() => {
              opened.done();
              setOpened(null);
            }}
          />
        </Dialog>
      )}
      {starting !== null && projectId && <NewSessionDialog projectId={projectId} open onClose={() => setStarting(null)} initialPrompt={starting} />}
      {refused && (
        <p role="status" className="self-start rounded-lg border border-[#6a4a1c] bg-[#221b10] px-3 py-2 text-[13px] text-[#e8cf9f]">
          {refused}
        </p>
      )}
    </div>
  );
}

/** Above a working copy's view: whose it is, and the way back to the installed version. */
function DevMark({ view, collection }: { view: PluginView; collection: string }) {
  const develop = useDevelopPlugin(collection, view.plugin);

  return (
    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 px-3 pt-2 text-[12px] sm:px-4">
      <span className="rounded bg-accent-soft px-1.5 py-0.5 text-[#ffb98a]">Development version</span>
      <span className="text-subtle">Your working copy of {view.plugin_name}: it reloads when it changes.</span>
      {view.dev?.problem && <span className="text-[#ffb3ab]">Its WebAssembly doesn&apos;t run: {view.dev.problem}</span>}
      <button type="button" className="text-accent hover:underline" disabled={develop.isPending} onClick={() => develop.mutate(false)}>
        Stop developing
      </button>
      <ErrorText error={develop.error} />
    </div>
  );
}
