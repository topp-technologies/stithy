import { useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Link } from "@tanstack/react-router";
import { FileText, RefreshCw, Settings, ShieldCheck, SquareTerminal, Trash2, Upload } from "lucide-react";

import type { ApiScope, KindSpec, Manifest, Permissions, PluginInfo, PluginUse, ViewPlace, ViewSpec } from "../api";
import { useMultiUser } from "../system";
import { UsedBy } from "../team/TeamPlugins";
import { apiScopeOrder, apiScopes } from "../views";
import { RemovePluginDialog } from "../components/RemovePlugin";
import { Dialog, DialogFooter } from "../components/Dialog";
import { MoreMenu } from "../components/MoreMenu";
import { Button, ErrorText, timeAgo } from "../components/ui";
import {
  harnessesQuery,
  pluginLogQuery,
  failingConnectionsQuery,
  projectsQuery,
  useEnablePlugin,
  useGrantPlugin,
  useInstallPlugin,
  usePluginProjects,
} from "../queries";

/** The digest a plugin of views alone has: that of no WebAssembly (it identifies nothing). */
const NO_WASM = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/** A host as people read it: a tracker's `{connection}` is each connection's address. */
const hostWords = (host: string) => (host === "{connection}" ? "the addresses of its connections" : host === "*" ? "any site on the internet" : host);

/** What a long-lived plugin may hear of, as people read it. */
const eventWords = {
  "task.created": "Tasks made",
  "task.changed": "Tasks changed",
  "task.removed": "Tasks removed",
  "session.ended": "Agents that ended",
  "issue.changed": "Tracker issues changed",
  "branch.pushed": "Branches pushed",
  "tag.pushed": "Tags pushed",
  "checks.finished": "Checks that finished",
  "question.answered": "Questions people answered",
  "project.removed": "Projects deleted",
  "usage.recorded": "What agents spent",
} satisfies Record<string, string>;

const eventWord = (event: string) => (Object.entries(eventWords).find(([name]) => name === event)?.[1] ?? event).toLowerCase();

/** What it may do, in a few words: "reach api.example.com, keep 64 KiB". */
export function permissionWords(p: Permissions): string {
  const api = apiScopeOrder.flatMap((s) => (p.api.includes(s) ? [apiScopes[s].title.toLowerCase()] : []));

  const parts = [
    ...(p.http.length ? [`reach ${p.http.map(hostWords).join(", ")}`] : []),
    ...(p.private_network ? ["private networks"] : []),
    ...(p.storage_kib ? [`keep ${p.storage_kib} KiB`] : []),
    ...(p.database_kib ? [`keep ${p.database_kib} KiB in the database`] : []),
    ...api,
    ...(p.events.length ? [`hear of ${p.events.map(eventWord).join(", ")}`] : []),
    ...(p.webhooks.length ? [`take requests at ${p.webhooks.join(", ")}`] : []),
    ...(p.agent_context ? ["add to what agents start with"] : []),
    ...(p.act_as.length ? ["act as people who let it"] : []),
    ...(p.connections ? ["read through connections"] : []),
    ...(p.mcp ? ["call MCP tools"] : []),
    ...(p.repository ? ["read repositories"] : []),
    ...(p.steps ? ["run steps as people (tasks, agents, commands)"] : []),
    ...(p.needs ? ["ask people for something"] : []),
    ...(p.holds ? ["pause agents"] : []),
    ...(p.mail ? ["send e-mail"] : []),
  ];

  return parts.length ? parts.join(", ") : "nothing outside itself";
}

/** What `now` asks beyond `before`: what an update adds. */
export function morePermissions(now: Permissions, before: Permissions): Permissions {
  return {
    storage_kib: now.storage_kib > before.storage_kib ? now.storage_kib : 0,
    http: now.http.filter((h) => !before.http.includes(h)),
    private_network: now.private_network && !before.private_network,
    files: now.files.filter((f) => !before.files.includes(f)),
    programs: now.programs.filter((x) => !before.programs.includes(x)),
    api: now.api.filter((a) => !before.api.includes(a)),
    database_kib: now.database_kib > before.database_kib ? now.database_kib : 0,
    events: now.events.filter((e) => !before.events.includes(e)),
    webhooks: now.webhooks.filter((w) => !before.webhooks.includes(w)),
    agent_context: now.agent_context && !before.agent_context,
    act_as: now.act_as.filter((a) => !before.act_as.includes(a)),
    connections: now.connections && !before.connections,
    mcp: now.mcp && !before.mcp,
    repository: now.repository && !before.repository,
    steps: now.steps && !before.steps,
    needs: now.needs && !before.needs,
    holds: now.holds && !before.holds,
    mail: now.mail && !before.mail,
  };
}

/** What a harness may do in its agents' accounts: "run claude · read and write ~/.claude". */
export function accountWords(p: Permissions): string {
  const parts = [...(p.programs.length ? [`run ${p.programs.join(", ")}`] : []), ...(p.files.length ? [`read and write ${p.files.join(", ")}`] : [])];

  return parts.length ? parts.join(" · ") : "nothing in the accounts";
}

/** What agents call a plugin's tool: `deploy_desk_deploy_status`. */
export function toolName(plugin: string, tool: string): string {
  return `${plugin.replaceAll("-", "_")}_${tool}`;
}

/** Those that came with Stithy first, in the order agents are offered; then by name. */
const asks = (p: Permissions) => p.http.length > 0 || p.private_network || p.storage_kib > 0 || p.files.length > 0 || p.programs.length > 0 || p.api.length > 0 || p.database_kib > 0 || p.events.length > 0 || p.webhooks.length > 0 || p.agent_context || p.act_as.length > 0 || p.connections || p.mcp || p.repository || p.steps || p.needs || p.holds || p.mail;

/** Where a view shows, as people read it. */
export const viewPlaceWords: Record<ViewPlace, string> = { board: "Board view", task: "Task tab", task_details: "Task details", page: "Page", settings: "Settings page", project_settings: "Project settings", home: "Page in the menu", assistant: "Beside the assistant", dialog: "Dialog", workflow: "Panel in the workflow editor" };

function KindChip({ kind }: { kind: KindSpec }) {
  const gate = kind.group === "gate";

  return (
    <span className={clsx("inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[12.5px]", gate ? "bg-[#1d2530] text-[#9cc3ee]" : "bg-surface-2 text-fg-2")}>
      {gate && <ShieldCheck size={12} aria-hidden="true" />}
      {gate ? "Gate" : "Step"} · {kind.label}
    </span>
  );
}

function HarnessChip({ name }: { name: string }) {
  return (
    <span className="inline-flex items-center gap-1 rounded-md bg-[#2a1f14] px-2 py-0.5 text-[12.5px] text-[#ffb27a]">
      <SquareTerminal size={12} aria-hidden="true" />
      Harness · {name}
    </span>
  );
}

function StateText({ plugin }: { plugin: PluginInfo }) {
  const [text, tone] =
    plugin.state === "running" ? ["running", "text-[#6fcf8a]"] : plugin.state === "stopped" ? ["stopped", "text-[#ff8a80]"] : plugin.state === "needs_grant" ? ["waits for you", "text-waiting"] : ["off", "text-subtle"];

  return <span className={clsx("text-[12px]", tone)}>● {text}</span>;
}

/** "harness-claude 1.0.0 · came with Stithy", or its author. */
function Origin({ plugin }: { plugin: PluginInfo }) {
  const { manifest } = plugin;

  return (
    <span className="font-mono text-[12px] text-subtle">
      {manifest.id} {manifest.version}
      {plugin.catalog === "stithy" ? " · from Stithy's catalog" : manifest.author && ` · by ${manifest.author}`}
    </span>
  );
}

/** A size as people read it: "256 MB", "64 KB". */
const sizeWords = (kib: number) => (kib >= 1024 ? `${Math.round(kib / 102.4) / 10} MB` : `${kib} KB`);

/** What it may do, by where: in Stithy, outside it, for agents, what it hears of and keeps. Empty: nothing beyond itself. */
export function mayGroups(p: Permissions, harness: boolean): [string, string][] {
  const stithy = [
    ...apiScopeOrder.flatMap((s) => (p.api.includes(s) ? [apiScopes[s].title.toLowerCase()] : [])),
    ...(p.act_as.length ? ["act as people who let it, when nobody looks"] : []),
    ...(p.steps ? ["run steps as people (tasks, agents, commands)"] : []),
    ...(p.needs ? ["ask people for something"] : []),
    ...(p.holds ? ["pause agents until it lets them go on"] : []),
    ...(p.mail ? ["send e-mail the way this server sends its own"] : []),
  ];

  const outside = [
    ...(p.http.length ? [`reach ${p.http.map(hostWords).join(", ")}`] : []),
    ...(p.private_network ? ["your own network"] : []),
    ...(p.connections ? ["read through the projects' connections"] : []),
    ...(p.mcp ? ["call the projects' MCP tools"] : []),
    ...(p.repository ? ["read the projects' repositories"] : []),
    ...(p.webhooks.length ? ["take requests from other tools"] : []),
  ];

  const keeps = [...(p.storage_kib ? [`up to ${sizeWords(p.storage_kib)}`] : []), ...(p.database_kib ? [`up to ${sizeWords(p.database_kib)} in Stithy's database`] : [])];

  const groups: [string, string[]][] = [
    ["In agents' accounts", harness ? [accountWords(p)] : []],
    ["In Stithy", stithy],
    ["Outside", outside],
    ["For agents", p.agent_context ? ["add to what agents start with"] : []],
    ["Hears of", p.events.map(eventWord)],
    ["Keeps", keeps],
  ];

  return groups.flatMap(([title, parts]) => (parts.length ? [[title, `${parts.join(", ")[0]?.toUpperCase() ?? ""}${parts.join(", ").slice(1)}`]] : []));
}

/** Where a view shows, as what it adds: "A page" (in each project's top bar). None: a part of another view. */
const viewAdds: Record<ViewPlace, [string, string] | null> = {
  page: ["A page", "in each project's top bar"],
  task: ["A tab on tasks", "on each task's page"],
  task_details: ["A part of tasks' details", "beside each task's timeline"],
  board: ["A board view", "picked above the board, beside the others"],
  project_settings: ["A project setting", "in each project's settings"],
  settings: ["A settings page", "on its page in the marketplace"],
  home: ["A page in the menu", "outside projects"],
  assistant: ["A card beside the assistant", "while it has something to show"],
  dialog: null,
  workflow: ["A panel", "in each workflow's editor"],
};

/** What a plugin adds to Stithy, each as a title and a line. */
export function addsOf(m: Manifest): { title: string; detail: string }[] {
  const steps = m.kinds.filter((k) => k.group !== "gate");
  const gates = m.kinds.filter((k) => k.group === "gate");

  const views = m.views.flatMap((v) => {
    const adds = viewAdds[v.place];

    return adds ? [{ title: `${adds[0]}: ${v.name}`, detail: adds[1] }] : [];
  });

  return [
    ...(m.harness ? [{ title: "A coding agent", detail: "offered when an agent starts" }] : []),
    ...(m.tracker !== undefined ? [{ title: "A tracker", detail: "projects import its issues under their settings' Connections" }] : []),
    ...(m.channel !== undefined ? [{ title: "A notification channel", detail: "each person picks it under Settings → Notifications" }] : []),
    ...views,
    ...(steps.length ? [{ title: steps.length === 1 ? `A step: ${steps[0]?.label ?? ""}` : `${steps.length} steps`, detail: steps.length === 1 ? "for workflows and automations" : steps.map((k) => k.label).join(", ") }] : []),
    ...(gates.length ? [{ title: gates.length === 1 ? `A gate: ${gates[0]?.label ?? ""}` : `${gates.length} gates`, detail: gates.length === 1 ? "holds a task until it says yes" : gates.map((k) => k.label).join(", ") }] : []),
    ...(m.tools.length ? [{ title: m.tools.length === 1 ? "A tool for agents" : `${m.tools.length} tools for agents`, detail: m.tools.map((t) => t.name.replaceAll("_", " ")).join(", ") }] : []),
  ];
}

/** In a line: "A page: Knowledge · A tab on tasks: Knowledge · 4 tools for agents". */
/** What keeps it from doing its part, as the list of installed plugins says it: stopped, a problem, its program missing, connections failing. */
export function usePluginProblem(plugin: PluginInfo): string | null {
  const { manifest } = plugin;
  const failing = useQuery({ ...failingConnectionsQuery, enabled: manifest.tracker !== undefined }).data?.find((f) => f.tracker === manifest.tracker?.id)?.connections ?? 0;
  const program = useQuery({ ...harnessesQuery, enabled: !!manifest.harness }).data?.find((h) => h.harness === plugin.harness);
  const missing = program && !program.descriptor.tutorial_only && !program.installed;

  if (plugin.state === "stopped") return `${plugin.problem ?? "Stopped"}: what it adds waits until you turn it on again.`;

  if (plugin.problem) return plugin.problem;

  if (missing) return `${program.descriptor.program} isn't installed on this server: agents can't start it.`;

  if (failing > 0) return failing === 1 ? "A project's connection to it fails to sync." : `${failing} connections to it fail to sync.`;

  return null;
}

function GroupTitle({ id, children }: { id: string; children: ReactNode }) {
  return (
    <h2 id={id} className="font-mono text-[12px] tracking-[0.1em] text-subtle uppercase">
      {children}
    </h2>
  );
}

/** What each plugin adds, in words: on its marketplace page and card. */
/**
 * An installed plugin on its marketplace page, for those who manage it: its
 * state and switch, what it adds and may do, where it's used, its log, and
 * the technical details last. `allow`: open what it asks at once.
 */
export function InstalledPlugin({ plugin, allow, onAllowClosed, onRemoved }: { plugin: PluginInfo; allow: boolean; onAllowClosed: () => void; onRemoved: () => void }) {
  const enable = useEnablePlugin();
  const install = useInstallPlugin();
  const file = useRef<HTMLInputElement>(null);
  const [granting, setGranting] = useState(allow);
  const [log, setLog] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [where, setWhere] = useState(false);
  const projects = useQuery(projectsQuery).data ?? [];
  const several = useMultiUser();

  const { manifest } = plugin;
  const harness = manifest.harness;
  const tracker = manifest.tracker !== undefined;
  const channel = manifest.channel !== undefined;
  const on = plugin.state === "running";
  const stopped = plugin.state === "stopped";
  const usedIn = plugin.projects ? (plugin.projects.length ? projects.filter((p) => plugin.projects?.includes(p.id)).map((p) => p.name).join(", ") || "no project" : "no project") : "every project";
  const usedBy = several && (manifest.tools.length > 0 || manifest.views.some((v) => v.place !== "settings"));
  const may = mayGroups(plugin.state === "needs_grant" ? manifest.permissions : plugin.granted, !!harness);
  const adds = addsOf(manifest);

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center gap-2">
        <StateText plugin={plugin} />
        <span className="flex-1" />
        {plugin.state === "needs_grant" ? (
          <Button variant="primary" onClick={() => setGranting(true)}>
            Review and allow
          </Button>
        ) : (
          <Button disabled={enable.isPending} onClick={() => enable.mutate({ id: manifest.id, enabled: !on })}>
            {stopped && <RefreshCw size={14} aria-hidden="true" />}
            {on ? "Turn off" : "Turn on"}
          </Button>
        )}
        <MoreMenu
          label={`More for ${manifest.name}`}
          items={[
            { label: "Log", icon: <FileText size={14} />, onSelect: () => setLog(true) },
            { label: "Update from a package…", icon: <Upload size={14} />, onSelect: () => file.current?.click() },
            { label: "Remove…", icon: <Trash2 size={14} />, danger: true, onSelect: () => setRemoving(true) },
          ]}
        />
        <input
          ref={file}
          type="file"
          accept=".stithy"
          aria-label="Plugin package"
          className="hidden"
          onChange={(e) => {
            const f = e.target.files?.[0];

            if (f) install.mutate(f, { onSuccess: (info) => setGranting(info.state === "needs_grant") });
            e.target.value = "";
          }}
        />
      </div>
      <ErrorText error={enable.error ?? install.error} onDismiss={() => (enable.reset(), install.reset())} />
      {stopped && (
        <p role="alert" className="text-[13px] text-[#ffb3ab]">
          {plugin.problem ?? "Stopped"}. What it adds waits until you turn it on again.{" "}
          <button type="button" className="text-accent underline" onClick={() => setLog(true)}>
            Show the log
          </button>
        </p>
      )}
      {!stopped && plugin.problem && <p className="text-[13px] text-waiting">{plugin.problem}</p>}
      {harness && (
        <p className="text-[13px] text-muted">
          <ProgramInstalled plugin={plugin} />
        </p>
      )}

      {adds.length > 0 && (
        <section aria-labelledby="plugin-adds" className="flex flex-col gap-2">
          <GroupTitle id="plugin-adds">What it adds</GroupTitle>
          <ul className="grid gap-2 sm:grid-cols-2">
            {adds.map((a) => (
              <li key={a.title} className="flex flex-col gap-0.5 rounded-lg border border-line bg-surface px-3 py-2.5">
                <b className="font-semibold">{a.title}</b>
                <span className="text-[12.5px] text-subtle">{a.detail}</span>
              </li>
            ))}
          </ul>
          {on &&
            manifest.views
              .flatMap((v) => (v.place === "settings" ? [v] : []))
              .map((v) => (
                <Link key={v.id} to="/settings/plugins/$pluginId/$viewId" params={{ pluginId: manifest.id, viewId: v.id }} className="inline-flex min-h-9 w-fit items-center gap-1.5 rounded-lg border border-line-strong px-3 text-[13px] text-fg-2 hover:bg-surface-2 max-sm:min-h-11">
                  <Settings size={14} aria-hidden="true" /> {v.name}
                </Link>
              ))}
        </section>
      )}

      <section aria-labelledby="plugin-may" className="flex flex-col gap-2">
        <div className="flex items-center gap-3">
          <GroupTitle id="plugin-may">{plugin.state === "needs_grant" ? "What it asks to do" : "What it may do"}</GroupTitle>
          <span className="flex-1" />
          {plugin.state !== "needs_grant" && asks(manifest.permissions) && (
            <button type="button" className="text-[13px] text-accent hover:underline" onClick={() => setGranting(true)}>
              Change…
            </button>
          )}
        </div>
        {may.length > 0 ? (
          <dl className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
            {may.map(([title, text]) => (
              <div key={title} className="flex gap-3 px-3.5 py-2.5 max-sm:flex-col max-sm:gap-0.5">
                <dt className="w-36 shrink-0 font-semibold">{title}</dt>
                <dd className="text-fg-2">{text}</dd>
              </div>
            ))}
          </dl>
        ) : (
          <p className="text-[13.5px] text-muted">Nothing beyond itself.</p>
        )}
        {!harness && !tracker && !channel && (
          <p className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[13px] text-muted">
            <button type="button" className="rounded-md border border-line-strong px-2 py-0.5 text-fg-2 hover:bg-surface-2 max-sm:py-2" onClick={() => setWhere(true)}>
              Used in {usedIn}
            </button>
            {usedBy && <UsedBy plugin={plugin} />}
          </p>
        )}
      </section>

      <details className="rounded-xl border border-line bg-surface px-3.5 py-2.5">
        <summary className="cursor-pointer font-semibold">For developers</summary>
        <div className="flex flex-col gap-2 pt-2.5 text-[12.5px] text-muted">
          <Origin plugin={plugin} />
          {manifest.tools.length > 0 && (
            <ul aria-label="Tools it gives agents" className="flex flex-col gap-1.5">
              {manifest.tools.map((t) => (
                <li key={t.name} className="flex flex-col">
                  <span className="font-mono break-all text-fg-2">{toolName(manifest.id, t.name)}</span>
                  <span className="whitespace-pre-line">{t.description}</span>
                </li>
              ))}
            </ul>
          )}
          {(manifest.kinds.length > 0 || manifest.views.length > 0 || harness) && (
            <div className="flex flex-wrap gap-1.5" aria-label="It brings">
              {harness && <HarnessChip name={manifest.name} />}
              {manifest.kinds.map((k) => (
                <KindChip key={k.id} kind={k} />
              ))}
              {manifest.views.map((v) => (
                <ViewChip key={`${v.place}.${v.id}`} view={v} />
              ))}
            </div>
          )}
          <span>Asks for: {harness ? accountWords(manifest.permissions) : permissionWords(manifest.permissions)}</span>
        </div>
      </details>

      {granting && <GrantDialog key={manifest.id} plugin={plugin} onClose={() => (setGranting(false), onAllowClosed())} />}
      {log && <LogDialog plugin={plugin} onClose={() => setLog(false)} />}
      {where && <ProjectsDialog plugin={plugin} onClose={() => setWhere(false)} />}
      <RemovePluginDialog plugin={plugin} open={removing} onClose={() => setRemoving(false)} onRemoved={onRemoved} />
    </div>
  );
}

/** "2.1.340 installed", "not installed": the harness's own program in the viewer's account. */
function ProgramInstalled({ plugin }: { plugin: PluginInfo }) {
  const listing = useQuery(harnessesQuery).data?.find((h) => h.harness === plugin.harness);

  if (!listing) return null;

  if (listing.descriptor.tutorial_only) return <span>needs nothing installed</span>;

  return <span>{listing.installed ? `${listing.version ?? listing.descriptor.program} installed` : `${listing.descriptor.program} not installed`}</span>;
}

/** Every project, or only the ones picked. */
function WhereFields({ all, picked, onAll, onPicked }: { all: boolean; picked: string[]; onAll: (all: boolean) => void; onPicked: (ids: string[]) => void }) {
  const projects = useQuery(projectsQuery).data ?? [];

  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 text-[12px] text-subtle">Used in</legend>
      <div className="flex flex-wrap gap-2">
        {[
          [true, "every project"],
          [false, "only some"],
        ].map(([value, text]) => (
          <label key={String(value)} className={clsx("flex min-h-9 items-center gap-2 rounded-lg border px-3", all === value ? "border-accent bg-accent/10" : "border-line-strong")}>
            <input type="radio" name="where" checked={all === value} onChange={() => onAll(value === true)} className="accent-[var(--color-accent)]" />
            {text}
          </label>
        ))}
      </div>
      {!all && (
        <div className="flex flex-col gap-1.5 pl-1">
          {projects.map((p) => (
            <label key={p.id} className="flex min-h-8 items-center gap-2 text-fg-2">
              <input
                type="checkbox"
                checked={picked.includes(p.id)}
                onChange={(e) => onPicked(e.target.checked ? [...picked, p.id] : picked.filter((id) => id !== p.id))}
                className="size-4 accent-[var(--color-accent)]"
              />
              {p.name}
            </label>
          ))}
        </div>
      )}
    </fieldset>
  );
}

function Ask({ checked, onChange, title, children }: { checked: boolean; onChange: (on: boolean) => void; title: string; children: ReactNode }) {
  return (
    <label className="flex items-start gap-3 rounded-xl border border-line-strong bg-surface px-3.5 py-3">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]" />
      <span className="flex flex-col">
        <b className="font-medium">{title}</b>
        <span className="text-[13px] text-muted">{children}</span>
      </span>
    </label>
  );
}

export function ViewChip({ view }: { view: ViewSpec }) {
  return <span className="inline-flex items-center rounded-md bg-surface-2 px-2 py-0.5 text-[12.5px] text-fg-2">{viewPlaceWords[view.place]} · {view.name}</span>;
}

/** Turning a person's own plugin on for oneself: what they allowed it, if it is on; what to do with what they tick. */
export interface OwnUse {
  used?: PluginUse;
  /** Saves what they ticked, and where (none: every project of theirs). */
  save: (granted: Permissions, projects: string[] | null) => void;
  pending: boolean;
  error: Error | null;
}

/** What a plugin asks, each allowed or not, and (steps and gates) where it's used. With `own`: as a person turns their own plugin on for themselves. */
/** `install`: not installed yet (the marketplace's Install): it is installed when allowed, and nothing happens on Cancel. */
export function GrantDialog({ plugin, onClose, own, install }: { plugin: PluginInfo; onClose: () => void; own?: OwnUse; install?: () => Promise<PluginInfo> }) {
  const { manifest } = plugin;
  const asked = manifest.permissions;
  const harness = manifest.harness;
  const first = own ? !own.used : plugin.state === "needs_grant";
  // Waiting, everything asked is ticked; later what was allowed.
  // An update asking for more: what they allowed, and the new parts ticked.
  const added = own?.used ? morePermissions(asked, own.used.asked) : null;
  const start = own ? (own.used && added ? { ...own.used.granted, storage_kib: Math.max(own.used.granted.storage_kib, added.storage_kib), http: [...own.used.granted.http, ...added.http], private_network: own.used.granted.private_network || added.private_network, api: [...own.used.granted.api, ...added.api], database_kib: Math.max(own.used.granted.database_kib, added.database_kib), events: [...own.used.granted.events, ...added.events], webhooks: [...own.used.granted.webhooks, ...added.webhooks], agent_context: own.used.granted.agent_context || added.agent_context, act_as: [...own.used.granted.act_as, ...added.act_as], connections: own.used.granted.connections || added.connections, mcp: own.used.granted.mcp || added.mcp, repository: own.used.granted.repository || added.repository, steps: own.used.granted.steps || added.steps, needs: own.used.granted.needs || added.needs, holds: own.used.granted.holds || added.holds, mail: own.used.granted.mail || added.mail } : asked) : first ? asked : plugin.granted;
  const startProjects = own ? own.used?.projects : plugin.projects;
  const [hosts, setHosts] = useState<string[]>(start.http);
  const [storage, setStorage] = useState(start.storage_kib > 0);
  const [privateNet, setPrivateNet] = useState(start.private_network);
  const [programs, setPrograms] = useState<string[]>(start.programs);
  const [files, setFiles] = useState<string[]>(start.files);
  const [api, setApi] = useState<ApiScope[]>(start.api);
  const [database, setDatabase] = useState(start.database_kib > 0);
  const [events, setEvents] = useState<string[]>(start.events);
  const [webhooks, setWebhooks] = useState<string[]>(start.webhooks);
  const [agentContext, setAgentContext] = useState(start.agent_context);
  const [actAs, setActAs] = useState<ApiScope[]>(start.act_as);
  const [connections, setConnections] = useState(start.connections);
  const [mcp, setMcp] = useState(start.mcp);
  const [repository, setRepository] = useState(start.repository);
  const [steps, setSteps] = useState(start.steps);
  const [needs, setNeeds] = useState(start.needs);
  const [holds, setHolds] = useState(start.holds);
  const [mail, setMail] = useState(start.mail);
  const [all, setAll] = useState(!startProjects);
  const [picked, setPicked] = useState<string[]>(startProjects ?? []);
  const grant = useGrantPlugin();
  const installing = useMutation({ mutationFn: async () => install?.() });
  const pending = own ? own.pending : grant.isPending || installing.isPending;
  const toggle = (list: string[], item: string, on: boolean) => (on ? [...list, item] : list.filter((x) => x !== item));

  const save = () => {
    const granted: Permissions = { http: hosts, storage_kib: storage ? asked.storage_kib : 0, private_network: privateNet, files, programs, api, database_kib: database ? asked.database_kib : 0, events, webhooks, agent_context: agentContext, act_as: actAs, connections, mcp, repository, steps, needs, holds, mail };

    if (own) {
      own.save(granted, all ? null : picked);

      return;
    }

    const allow = () => grant.mutate({ id: manifest.id, granted, projects: harness || manifest.tracker !== undefined || manifest.channel !== undefined ? undefined : all ? null : picked }, { onSuccess: onClose });

    if (install) installing.mutate(undefined, { onSuccess: allow });
    else allow();
  };

  return (
    <Dialog open onClose={onClose} title={own ? (first ? `Turn on ${manifest.name} for yourself?` : `What ${manifest.name} may do for you`) : first ? `Allow ${manifest.name}?` : `What ${manifest.name} may do`}>
      <div className="flex flex-col gap-4 text-[13.5px]">
        <p className="font-mono text-[12px] text-subtle">
          {manifest.id} {manifest.version}
          {plugin.catalog === "stithy" ? " · from Stithy's catalog" : manifest.author && ` · by ${manifest.author}`}
          {plugin.sha256 !== NO_WASM && ` · sha256 ${plugin.sha256.slice(0, 4)}…${plugin.sha256.slice(-4)}`}
        </p>
        {manifest.tools.length > 0 && (
          <p className="text-fg-2">
            Agents in the projects you pick can call its {manifest.tools.length === 1 ? "tool" : `${manifest.tools.length} tools`}: {manifest.tools.map((t) => toolName(manifest.id, t.name)).join(", ")}.
          </p>
        )}
        {(manifest.kinds.length > 0 || harness || manifest.views.length > 0) && (
          <div className="flex flex-col gap-1.5">
            <p className="text-[12px] text-subtle">It brings</p>
            <div className="flex flex-wrap gap-1.5">
              {harness && <HarnessChip name={manifest.name} />}
              {manifest.kinds.map((k) => (
                <KindChip key={k.id} kind={k} />
              ))}
              {manifest.views.map((v) => (
                <ViewChip key={`${v.place}.${v.id}`} view={v} />
              ))}
            </div>
          </div>
        )}
        {own && <p className="text-fg-2">It shows only to you and acts as you: it never sees or does more than you could, and you can turn it off at any time.</p>}
        {manifest.views.length > 0 && (
          <p className="text-fg-2">Its views run in a sealed frame: they can&apos;t read the page, your session or other sites. What they do with tasks goes through Stithy, as the person looking at them, and only as far as you allow here.</p>
        )}
        {harness && (
          <p className="rounded-xl border border-[#6a4a1c] bg-[#221b10] px-3.5 py-3 text-[13px] text-[#e6d3b0]">
            A harness works <b>in your agents&apos; accounts</b>: as you, or on a server with accounts as each person who starts one. Allow only harnesses you trust as you trust the agent itself.
          </p>
        )}
        <div className="flex flex-col gap-2">
          <p className="text-[12px] text-subtle">{!asks(asked) ? "It asks for nothing outside itself." : harness ? "It asks, in the agents' accounts" : "It asks to"}</p>
          {asked.programs.map((program) => (
            <Ask key={program} checked={programs.includes(program)} onChange={(on) => setPrograms(toggle(programs, program, on))} title={`Run ${program}`}>
              The agent itself; also to ask its version and its models.
            </Ask>
          ))}
          {asked.files.map((place) => (
            <Ask key={place} checked={files.includes(place)} onChange={(on) => setFiles(toggle(files, place, on))} title={`Read and write ${place}`}>
              Its settings and conversations: Stithy reads the chat from there, and a sandboxed agent may change it.
            </Ask>
          ))}
          {asked.http.map((host) => (
            <Ask key={host} checked={hosts.includes(host)} onChange={(on) => setHosts(toggle(hosts, host, on))} title={`Reach ${hostWords(host)}`}>
              {host === "{connection}"
                ? "The trackers your projects connect to, with the account and token given there."
                : manifest.channel !== undefined
                  ? "It sends there the notices people turn it on for: a title, a text and a link."
                  : manifest.tools.length > 0
                    ? "Its tools can send there what agents give them, and read the answer."
                    : "It can send what its steps are given (a task's title, a summary) to this host, and read the answer."}
            </Ask>
          ))}
          {asked.private_network && (
            <Ask checked={privateNet} onChange={setPrivateNet} title="Reach private networks">
              Its hosts may be on this server&apos;s own network, such as a server of your company.
            </Ask>
          )}
          {apiScopeOrder
            .flatMap((scope) => (asked.api.includes(scope) ? [scope] : []))
            .map((scope) => (
              <Ask key={scope} checked={api.includes(scope)} onChange={(on) => setApi(on ? [...api, scope] : api.filter((x) => x !== scope))} title={apiScopes[scope].title}>
                {apiScopes[scope].detail}
              </Ask>
            ))}
          {asked.storage_kib > 0 && (
            <Ask checked={storage} onChange={setStorage} title={`Keep ${asked.storage_kib} KiB`}>
              Its own storage on this server, for what it remembers between runs.
            </Ask>
          )}
          {asked.database_kib > 0 && (
            <Ask checked={database} onChange={setDatabase} title={`Keep ${asked.database_kib} KiB in the database`}>
              Tables of its own in Stithy&apos;s database{manifest.sql ? ", which it may also query with SQL" : ""}. It can&apos;t reach Stithy&apos;s tables or other plugins&apos;.
            </Ask>
          )}
          {asked.events.map((event) => (
            <Ask key={event} checked={events.includes(event)} onChange={(on) => setEvents(toggle(events, event, on))} title={`Hear of ${eventWord(event)}`}>
              It is told when this happens, with what changed, in the projects you pick.
            </Ask>
          ))}
          {asked.webhooks.map((hook) => (
            <Ask key={hook} checked={webhooks.includes(hook)} onChange={(on) => setWebhooks(toggle(webhooks, hook, on))} title={`Take requests at ${hook}`}>
              Anyone can send to /api/plugins/{manifest.id}/hooks/{hook}; the plugin checks who sent it, and answers.
            </Ask>
          ))}
          {asked.agent_context && (
            <Ask checked={agentContext} onChange={setAgentContext} title="Add to what agents start with">
              Text of its own after Stithy&apos;s, when an agent starts in the projects you pick.
            </Ask>
          )}
          {apiScopeOrder
            .flatMap((scope) => (asked.act_as.includes(scope) ? [scope] : []))
            .map((scope) => (
              <Ask key={`as-${scope}`} checked={actAs.includes(scope)} onChange={(on) => setActAs(on ? [...actAs, scope] : actAs.filter((x) => x !== scope))} title={`Ask people to let it ${apiScopes[scope].title.toLowerCase()} as them`}>
                Only as those who say yes, under Settings → Account, and never more than they could.
              </Ask>
            ))}
          {asked.connections && (
            <Ask checked={connections} onChange={setConnections} title="Read through the projects' connections">
              Issues from their trackers and pages from their sites (Confluence), with the accounts given there.
            </Ask>
          )}
          {asked.mcp && (
            <Ask checked={mcp} onChange={setMcp} title="Call the projects' MCP tools">
              The servers in a project&apos;s .mcp.json, in its sandbox, as the account of the person whose agent used them.
            </Ask>
          )}
          {asked.repository && (
            <Ask checked={repository} onChange={setRepository} title="Read the projects' repositories">
              Files on a branch or in a task&apos;s working copy, and what a task changed. Never writes.
            </Ask>
          )}
          {asked.steps && (
            <Ask checked={steps} onChange={setSteps} title="Run steps as people">
              Create tasks, start agents and run commands as workflows do: as the person it acts for, within what you allow above, or as one who let it act as them.
            </Ask>
          )}
          {asked.needs && (
            <Ask checked={needs} onChange={setNeeds} title="Ask people for something">
              Put something in a person&apos;s list of what waits for them (a run to approve, one that failed), and notify them as they chose.
            </Ask>
          )}
          {asked.holds && (
            <Ask checked={holds} onChange={setHolds} title="Pause agents">
              Stop a project&apos;s, a task&apos;s or a person&apos;s agents and keep new ones from starting (at a budget&apos;s limit, say), until it lets them go on.
            </Ask>
          )}
          {asked.mail && (
            <Ask checked={mail} onChange={setMail} title="Send e-mail">
              Send e-mail to any address, from this server&apos;s sender, the way it sends its own notifications.
            </Ask>
          )}
          {asks(asked) &&
            (harness ? (
              <p className="text-[13px] text-subtle">It never gets more than it asked, and nothing you untick: a call that needs it fails and its log says why. The projects&apos; folders are its agents&apos; to work in, as for every agent.</p>
            ) : (
              <p className="text-[13px] text-subtle">It can&apos;t read your files, run programs or reach other hosts, and gets nothing you untick. {manifest.tools.length > 0 ? "A tool that needs what it didn't get tells the agent why." : manifest.kinds.length === 0 && manifest.views.length > 0 ? "A view that asks for what it didn't get is told no, and why." : "A step that needs what it didn't get fails and says why."}</p>
            ))}
        </div>
        {!harness && manifest.tracker === undefined && manifest.channel === undefined && <WhereFields all={all} picked={picked} onAll={setAll} onPicked={setPicked} />}
        <ErrorText error={own ? own.error : (installing.error ?? grant.error)} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button onClick={onClose}>{install ? "Cancel" : first ? "Not now" : "Cancel"}</Button>
            <Button variant="primary" disabled={pending} onClick={save}>
              {own ? (first ? "Turn on for me" : "Save") : install ? (installing.isPending ? "Installing…" : "Install and allow") : first ? "Allow and turn on" : "Save"}
            </Button>
          </div>
        </DialogFooter>
      </div>
    </Dialog>
  );
}

function ProjectsDialog({ plugin, onClose }: { plugin: PluginInfo; onClose: () => void }) {
  const [all, setAll] = useState(!plugin.projects);
  const [picked, setPicked] = useState<string[]>(plugin.projects ?? []);
  const save = usePluginProjects();

  return (
    <Dialog open onClose={onClose} title={`Where ${plugin.manifest.name} is used`}>
      <div className="flex flex-col gap-4 text-[13.5px]">
        <WhereFields all={all} picked={picked} onAll={setAll} onPicked={setPicked} />
        <p className="text-[13px] text-subtle">In other projects its steps and gates aren&apos;t offered, and where they&apos;re used they fail.</p>
        <ErrorText error={save.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="primary" disabled={save.isPending} onClick={() => save.mutate({ id: plugin.manifest.id, projects: all ? null : picked }, { onSuccess: onClose })}>
              Save
            </Button>
          </div>
        </DialogFooter>
      </div>
    </Dialog>
  );
}

const levelTone = (level: string) => (level === "failure" || level === "error" ? "text-[#ff8a80]" : level === "warn" ? "text-waiting" : "text-muted");

function LogDialog({ plugin, onClose }: { plugin: PluginInfo; onClose: () => void }) {
  const log = useQuery(pluginLogQuery(plugin.manifest.id));
  const enable = useEnablePlugin();
  const [failures, setFailures] = useState(false);
  const lines = (log.data ?? []).filter((l) => !failures || l.level === "failure" || l.level === "error");

  return (
    <Dialog open onClose={onClose} title={`${plugin.manifest.name} · log`} wide>
      <div className="flex flex-col gap-3 text-[13.5px]">
        {plugin.state === "stopped" && (
          <div role="alert" className="flex flex-wrap items-center gap-3 rounded-xl border border-[#6a2a24] bg-[#2a1616] px-3.5 py-3">
            <p className="min-w-48 flex-1 text-[#ffb3ab]">{plugin.problem ?? "Stopped."}</p>
            <Button variant="primary" disabled={enable.isPending} onClick={() => enable.mutate({ id: plugin.manifest.id, enabled: true })}>
              Turn on
            </Button>
          </div>
        )}
        <div className="flex gap-2" role="group" aria-label="Show">
          {[
            [false, "All"],
            [true, "Failures"],
          ].map(([value, text]) => (
            <button
              key={String(value)}
              type="button"
              aria-pressed={failures === value}
              onClick={() => setFailures(value === true)}
              className={clsx("min-h-8 rounded-full px-3 text-[13px] max-sm:min-h-10", failures === value ? "bg-surface-2 text-fg" : "border border-line-strong text-muted")}
            >
              {text}
            </button>
          ))}
        </div>
        <ErrorText error={log.error ?? enable.error} />
        <ol aria-label="Log" className="flex max-h-[50vh] flex-col gap-0.5 overflow-auto rounded-lg border border-line bg-bg px-3 py-2 font-mono text-[12px] leading-relaxed">
          {lines.map((l, i) => (
            <li key={i} className="break-words">
              <span className="text-subtle">{timeAgo(l.at)}</span> <span className={levelTone(l.level)}>{l.level}</span> {l.message}
            </li>
          ))}
          {log.data && lines.length === 0 && <li className="text-subtle">Nothing yet.</li>}
        </ol>
        <p className="text-[12.5px] text-subtle">What the plugin wrote, and each call that failed. The last 500 lines are kept.</p>
      </div>
    </Dialog>
  );
}
