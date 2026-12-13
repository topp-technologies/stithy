import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus, RefreshCw, Trash2, X } from "lucide-react";

import type {
  ImportSource,
  ImportSourceInput,
  ImportSources,
  SourceFailing,
  UnservedSource,
  WebhookSeen,
  MatchedBy,
  ProjectWorkflow,
  FormField,
  TrackerInfo,
  LabelRename,
  RuleField,
  WorkflowRule,
} from "../api";
import { defaultWorkflow } from "../workflows";
import { sessionQuery } from "../auth";
import { AssistantSettingsForm } from "../components/AssistantChat";
import { RemoveProject } from "../components/RemoveProject";
import { BackButton } from "../components/BackButton";
import { Dialog, DialogFooter } from "../components/Dialog";
import { usePeople } from "../components/Assignee";
import { Dropdown } from "../components/Dropdown";
import { displayName } from "../users";
import { LabelEditor, LabelPill } from "../components/Labels";
import { ProjectSandbox } from "../components/ProjectSandbox";
import { Button, ErrorText, Field, Input, PageHeader, Select, Textarea, ago } from "../components/ui";
import { ask } from "../components/Confirm";
import {
  boardQuery,
  importPeopleQuery,
  importsQuery,
  sourceWebhookQuery,
  projectsQuery,
  useDeleteSource,
  useMapImportPerson,
  useRemoveLabel,
  useRemoveProject,
  useSaveSource,
  useSyncSource,
  useTestSource,
} from "../queries";
import { PageSites } from "../components/PageSites";
import { CopyText } from "../components/CopyText";
import { useMultiUser } from "../system";
import { EscalationSection } from "../team/Escalation";
import { Members } from "../team/MembersDialog";
import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { usePluginViews, viewKey } from "../views";

const route = getRouteApi("/app/p/$projectId/settings");

/** What a tracker is called: its plugin's label, else its id. */
const trackerLabel = (trackers: TrackerInfo[], id: string) => trackers.find((t) => t.id === id)?.label ?? id;

const pollChoices = [
  { value: 0, label: "Only when I press Sync" },
  { value: 5, label: "Every 5 minutes" },
  { value: 15, label: "Every 15 minutes" },
  { value: 30, label: "Every 30 minutes" },
  { value: 60, label: "Every hour" },
  { value: 360, label: "Every 6 hours" },
  { value: 1440, label: "Once a day" },
];

const pollLabel = (m: number) => (m === 0 ? "on demand" : m < 60 ? `every ${m} min` : m < 1440 ? `every ${m / 60} h` : "daily");

/** The sections about the project's people, where several people sign in. */
const teamSections = [
  { id: "members", title: "Members" },
  { id: "escalation", title: "Escalation" },
];

/** The element that scrolls around `e` (scroll events don't bubble): the nearest ancestor that does, not the <main> around it. */
function scrollParent(e: HTMLElement | null): HTMLElement | null {
  let at = e?.parentElement ?? null;

  while (at && !/(auto|scroll)/.test(getComputedStyle(at).overflowY)) at = at.parentElement;

  return at;
}

/**
 * The section being read: the last one whose heading has scrolled past the
 * upper third of the page (the first one at the top, the last one at the end).
 */
function useCurrentSection(ids: string[]): string | undefined {
  const [current, setCurrent] = useState<string | undefined>(ids[0]);
  const key = ids.join(" ");

  useEffect(() => {
    const heading = document.getElementById(ids[0] ?? "");
    const scroller = scrollParent(heading);

    if (!scroller) return;
    // A link to a section (#connections): there, and kept there while the sections above it load, until the reader scrolls.
    let wanted = ids.find((id) => `#${id}` === location.hash);
    let pinned = !!wanted;

    // A section picked in the menu is marked at once, not where the page was before the jump.
    const picked = () => {
      wanted = ids.find((id) => `#${id}` === location.hash);
      pinned = !!wanted;
      update();
    };

    const unpin = () => {
      pinned = false;
      update();
    };

    const keep = () => {
      if (pinned && wanted) document.getElementById(wanted)?.scrollIntoView();
    };

    const update = () => {
      const line = scroller.getBoundingClientRect().top + scroller.clientHeight / 3;
      // At the end only once scrolled: a page still loading fits on the screen.
      const atEnd = scroller.scrollTop > 0 && scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 4;
      const passed = ids.filter((id) => (document.getElementById(id)?.getBoundingClientRect().top ?? Infinity) <= line);
      // The section a link led to stays marked until the reader scrolls: near the end of the page,
      // "at the end" would otherwise mark the last section instead.
      setCurrent(pinned && wanted ? wanted : atEnd ? ids.at(-1) : (passed.at(-1) ?? ids[0]));
    };

    keep();
    update();
    scroller.addEventListener("scroll", update, { passive: true });
    window.addEventListener("hashchange", picked);

    for (const e of ["wheel", "touchstart", "keydown", "pointerdown"]) scroller.addEventListener(e, unpin, { passive: true });

    // Sections that load later move the headings.
    const resized = new ResizeObserver(() => {
      keep();
      update();
    });

    for (const child of scroller.children) resized.observe(child);

    return () => {
      scroller.removeEventListener("scroll", update);
      window.removeEventListener("hashchange", picked);

      for (const e of ["wheel", "touchstart", "keydown", "pointerdown"]) scroller.removeEventListener(e, unpin);
      resized.disconnect();
    };
    // The ids are compared by their text.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return current;
}

/** The settings' sections, in order, for the side menu: everyone's, then those about its people. */
const sectionsAround = (team: { id: string; title: string }[]) => [
  ["general", "General"] as const,
  ["connections", "Connections"] as const,
  ["labels", "Labels"] as const,
  ["sandbox", "Sandbox"] as const,
  ["assistant", "Assistant"] as const,
  ...team.map((s) => [s.id, s.title] as const),
];

const sectionTitle = "scroll-mt-6 font-mono text-[11px] font-medium tracking-[0.1em] text-subtle";

/** A project's own settings: general facts, connections, labels, the sandbox, the assistant, members, plugins' parts (its budget). */
export function ProjectSettingsPage() {
  const { projectId } = route.useParams();
  const navigate = useNavigate();
  const toBoard = useCallback(() => void navigate({ to: "/p/$projectId/board", params: { projectId } }), [navigate, projectId]);
  const projects = useQuery(projectsQuery);
  const imports = useQuery(importsQuery(projectId));
  const board = useQuery(boardQuery(projectId));
  const me = useQuery(sessionQuery);
  const remove = useRemoveProject();
  const [editing, setEditing] = useState<ImportSource | "new" | null>(null);
  const [removing, setRemoving] = useState(false);
  const project = projects.data?.find((p) => p.id === projectId);
  // Sources hold credentials, so only the project's owners and admins edit them.
  const manage = project?.can_manage ?? false;
  // Plugins' sections, below Stithy's own.
  const settingsViews = usePluginViews(projectId, "project_settings");
  // A role says something only where others have one too.
  const several = useMultiUser();
  const team = several && project ? teamSections : [];
  // The plugins' sections (Budget, Knowledge) are in the menu too, by their names.
  const sections = [...sectionsAround(team), ...settingsViews.map((v) => [`plugin-${viewKey(v).replace("/", "-")}`, v.view.name] as const)];
  const current = useCurrentSection(sections.map(([id]) => id));

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title={`${project?.name ?? "Project"} settings`} leading={<BackButton up={toBoard} />} />
      <div className="mx-auto flex w-full max-w-5xl gap-10 p-4 sm:p-6">
        <nav aria-label="Project settings sections" className="sticky top-6 hidden h-fit w-48 shrink-0 flex-col gap-0.5 lg:flex">
          <span className="px-3 pb-2 font-mono text-[11px] tracking-[0.1em] text-subtle uppercase">{project?.name}</span>
          {sections.map(([id, label]) => (
            <a
              key={id}
              href={`#${id}`}
              aria-current={id === current ? "location" : undefined}
              className="rounded-md px-3 py-2 text-muted hover:bg-surface-2 hover:text-fg aria-[current]:bg-surface-2 aria-[current]:font-medium aria-[current]:text-fg"
            >
              {label}
            </a>
          ))}
        </nav>
        <div className="flex min-w-0 flex-1 flex-col gap-4">
          <h2 id="general" className={sectionTitle}>
            GENERAL
          </h2>
          {project && (
            <dl className="grid grid-cols-[8rem_minmax(0,1fr)] gap-x-4 gap-y-2.5 rounded-xl border border-line bg-surface px-4 py-3.5">
              <dt className="text-subtle">Name</dt>
              <dd className="font-medium">{project.name}</dd>
              <dt className="text-subtle">Folder</dt>
              <dd className="truncate font-mono text-[13px]" title={project.path}>
                {project.path}
                {project.bare && <span className="text-subtle"> (bare layout)</span>}
              </dd>
              <dt className="text-subtle">Default branch</dt>
              <dd className="font-mono text-[13px]">{project.default_branch}</dd>
              <dt className="text-subtle">{(board.data?.workflows.length ?? 0) > 1 ? "Workflows" : "Workflow"}</dt>
              <dd>
                {board.data?.workflows.map((w) => w.workflow.name + (w.is_default && board.data!.workflows.length > 1 ? " (default)" : "")).join(", ")}{" "}
                {/* A member only looks at the workflow: "Edit" would promise more. */}
                <Link to="/p/$projectId/workflow" params={{ projectId }} className="ml-1 inline-block text-accent hover:underline max-sm:-my-2.5 max-sm:px-1 max-sm:py-2.5">
                  {manage ? "Edit" : "View"}
                </Link>
              </dd>
              {several && (
                <>
                  <dt className="text-subtle">Your role</dt>
                  <dd>{project.role ?? (me.data?.user.is_admin ? "admin" : "member")}</dd>
                </>
              )}
            </dl>
          )}

          <div className="mt-6 flex items-center gap-3">
            <h2 id="connections" className={clsx(sectionTitle, "flex-1")}>
              CONNECTIONS
            </h2>
            {manage && (
              <Button onClick={() => setEditing("new")}>
                <Plus size={14} aria-hidden="true" /> Add a connection
              </Button>
            )}
          </div>
          <p className="text-[12px] text-subtle">
            The trackers and forges this project works with, each through a tracker plugin: issues come in as tasks and are
            updated when they change there (edits you make here are kept), and pull requests of task branches open there.
          </p>
          <ErrorText error={imports.error} />
          {imports.data?.sources.length === 0 && (
            <div className="rounded-xl border border-dashed border-line-strong px-4 py-6 text-center text-muted">
              No connections yet. Connect Jira, GitHub or GitLab to bring in issues as tasks, or a forge for the pull requests of tasks.
            </div>
          )}
          {imports.data?.sources.map((s) => (
            <SourceCard key={s.id} source={s} label={trackerLabel(imports.data.trackers, s.tracker)} unserved={imports.data.unserved.find((u) => u.source === s.id)?.needs} delivery={imports.data.deliveries.find((d) => d.source === s.id)} failing={imports.data.failing.find((f) => f.source === s.id)} onEdit={manage ? () => setEditing(s) : undefined} />
          ))}

          <PageSites projectId={projectId} canEdit={manage} />

          <h2 id="labels" className={clsx(sectionTitle, "mt-6")}>
            LABELS
          </h2>
          <LabelsSection projectId={projectId} canEdit={manage} />

          <h2 id="sandbox" className={clsx(sectionTitle, "mt-6")}>
            SANDBOX
          </h2>
          <ProjectSandbox projectId={projectId} canEdit={manage} />

          <h2 id="assistant" className={clsx(sectionTitle, "mt-6")}>
            ASSISTANT
          </h2>
          <AssistantSettingsForm projectId={projectId} canEdit={manage} />

          {project &&
            team.map((section) => (
              <div key={section.id}>
                <h2 id={section.id} className={clsx(sectionTitle, "mt-6 mb-3")}>
                  {section.title.toUpperCase()}
                </h2>
                {section.id === "members" ? (
                  <div className="rounded-xl border border-line bg-surface px-4 py-3.5">
                    <Members project={project} onLeft={() => void navigate({ to: "/projects" })} />
                  </div>
                ) : (
                  <EscalationSection projectId={project.id} />
                )}
              </div>
            ))}

          {settingsViews.map((view) => (
            <div key={viewKey(view)}>
              <div className="mt-6 mb-3 flex items-center justify-between gap-2">
                <h2 id={`plugin-${viewKey(view).replace("/", "-")}`} className={sectionTitle}>
                  {view.view.name.toUpperCase()}
                </h2>
                <PluginAbout view={view} />
              </div>
              <PluginFrame view={view} projectId={projectId} fit />
            </div>
          ))}

          {/* Last, away from the settings one changes often. */}
          {manage && project && (
            <div className="mt-10 flex items-center gap-3 rounded-xl border border-[#5a2a2a] px-4 py-3">
              <p className="flex-1 text-[13px] text-muted">Removing the project keeps its files and worktrees on disk.</p>
              <Button
                variant="danger"
                onClick={() => {
                  remove.reset();
                  setRemoving(true);
                }}
              >
                <Trash2 size={14} aria-hidden="true" /> Remove project
              </Button>
            </div>
          )}
        </div>
      </div>
      {removing && project && (
        <RemoveProject
          project={project}
          tasks={board.data?.tasks.length ?? 0}
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(project.id, { onSuccess: () => void navigate({ to: "/projects" }) })}
          onClose={() => setRemoving(false)}
        />
      )}
      {imports.data && (
        <SourceDialog
          projectId={projectId}
          source={editing}
          suggestion={imports.data.suggestion}
          trackers={imports.data.trackers}
          ready={imports.data.ready}
          others={imports.data.sources}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}

/** The labels the project's tasks have, how many each, and taking one off all of them. */
function LabelsSection({ projectId, canEdit }: { projectId: string; canEdit: boolean }) {
  const board = useQuery(boardQuery(projectId));
  const remove = useRemoveLabel(projectId);
  const counts = new Map<string, number>();

  for (const t of board.data?.tasks ?? []) for (const l of t.labels) counts.set(l, (counts.get(l) ?? 0) + 1);
  const labels = [...counts].sort(([a], [b]) => a.localeCompare(b));

  const drop = async (label: string, n: number) => {
    if (await ask({ title: `Remove the label ${label}?`, text: `It comes off ${n === 1 ? "the task that has it" : `the ${n} tasks that have it`}; their timelines say so.`, confirm: "Remove", danger: true }))
      remove.mutate(label);
  };

  return (
    <>
      <p className="text-[12px] text-subtle">Labels are made where tasks get them (a task's details, New task, an import). These are the ones in use.</p>
      <ErrorText error={remove.error} />
      {board.data && labels.length === 0 ? (
        <p className="rounded-xl border border-dashed border-line-strong px-4 py-4 text-center text-muted">No task has a label yet.</p>
      ) : (
        <ul aria-label="Labels in use" className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          {labels.map(([label, n]) => (
            <li key={label} className="flex min-h-11 items-center gap-3 px-4 py-1.5">
              <LabelPill label={label} />
              <span className="flex-1 text-[12.5px] text-subtle">
                {n} task{n === 1 ? "" : "s"}
              </span>
              {canEdit && (
                <Button variant="ghost" aria-label={`Remove the label ${label}`} title="Take it off every task" disabled={remove.isPending} onClick={() => void drop(label, n)} className="text-danger">
                  <Trash2 size={14} aria-hidden="true" />
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

/** How a connection fares, in a word and a colour: the dot on its card. */
function health(s: ImportSource, unserved: UnservedSource["needs"] | undefined, failing: SourceFailing | undefined) {
  if (unserved) return { label: "Waits", dot: "bg-waiting" };

  if (!s.enabled) return { label: "Paused", dot: "bg-subtle" };

  if (failing) return { label: `Failing: ${failing.failures} ${failing.failures === 1 ? "sync" : "syncs in a row"}`, dot: "bg-[#f2a7a7]" };

  if (s.last_sync_at === null) return { label: "Never synced", dot: "bg-subtle" };

  return { label: "Healthy", dot: "bg-done" };
}

function SourceCard({ source: s, label, unserved, delivery, failing, onEdit }: { source: ImportSource; label: string; unserved?: UnservedSource["needs"]; delivery?: WebhookSeen; failing?: SourceFailing; onEdit?: () => void }) {
  const state = health(s, unserved, failing);
  const sync = useSyncSource();
  // Said for a while after pressing: "Synced just now" alone looked the same before and after.
  const [done, setDone] = useState<string | null>(null);
  useEffect(() => {
    if (!done) return;
    const t = setTimeout(() => setDone(null), 6000);

    return () => clearTimeout(t);
  }, [done]);

  return (
    <article className="flex flex-col gap-2.5 rounded-xl border border-line bg-surface px-4 py-3" aria-label={s.name}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span role="img" aria-label={state.label} title={state.label} className={clsx("size-2 shrink-0 rounded-full", state.dot)} />
        <span className="rounded bg-accent-soft px-1.5 py-px text-[11px] text-[#ffb98a]">{label}</span>
        <p className="min-w-0 flex-1 truncate font-medium">{s.name}</p>
        <div className="flex gap-2">
          <Button onClick={() => sync.mutate(s.id, { onSuccess: (r) => setDone(r.last_error ? null : `Synced: ${r.last_result ?? "nothing new"}.`) })} disabled={sync.isPending || !s.enabled || !!unserved} aria-label="Sync now" title="Sync now">
            {/* Only the icon on phones: the source's name needs the room. */}
            <RefreshCw size={14} aria-hidden="true" className={sync.isPending ? "animate-spin" : ""} />
            <span className="max-sm:hidden">Sync now</span>
          </Button>
          {onEdit && <Button onClick={onEdit}>Edit</Button>}
        </div>
      </div>
      <p className="truncate font-mono text-[12px] text-muted" title={s.query}>
        {s.query}
      </p>
      {unserved === "plugin" ? (
        <p className="text-[12px] text-waiting">
          Waits: no {label} plugin is installed and on. Kept as it is, and not synced. <PluginsHint />
        </p>
      ) : (
        <SyncStatus source={s} failing={failing} />
      )}
      {delivery && !unserved && (
        <p className="text-[12px] text-subtle">
          Webhook: last delivery {ago(delivery.at)} · {delivery.summary}
        </p>
      )}
      {done && (
        <p role="status" className="text-[12px] text-done">
          {done}
        </p>
      )}
      <ErrorText error={sync.error} />
    </article>
  );
}

/** Where the tracker sends what changes, so the connection syncs at once instead of on its schedule. */
function SourceWebhook({ source, place }: { source: ImportSource; place: string }) {
  const hook = useQuery(sourceWebhookQuery(source.id));
  const [shown, setShown] = useState(false);

  return (
    <fieldset className="flex min-w-0 flex-col gap-2 rounded-xl border border-line px-3 pt-1 pb-3">
      <legend className="px-1 font-medium">Changes at once</legend>
      <p className="text-[12px] text-subtle">
        Add a webhook in {place}. New issues, comments and reviews then arrive at once instead of with the next sync.
      </p>
      <ErrorText error={hook.error} />
      {hook.data && (
        <>
          <CopyText label="Address" text={`${window.location.origin}${hook.data.path}`} />
          {shown ? (
            <CopyText label="Secret" text={hook.data.secret} />
          ) : (
            <Button onClick={() => setShown(true)} className="self-start">
              Show the secret
            </Button>
          )}
        </>
      )}
    </fieldset>
  );
}

/** Where a tracker plugin is turned on: a link for an admin, whom to ask for anyone else. */
function PluginsHint() {
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;

  return admin ? (
    <>
      Add it, or turn it on, in the{" "}
      <Link to="/marketplace/$category" params={{ category: "trackers" }} className="text-accent underline">
        marketplace
      </Link>
      .
    </>
  ) : (
    "An admin turns it on in the marketplace."
  );
}

function SyncStatus({ source: s, failing }: { source: ImportSource; failing?: SourceFailing }) {
  const schedule = s.enabled ? pollLabel(s.poll_minutes) : "paused";

  if (s.last_error) {
    return (
      <div className="flex flex-col gap-1 text-[12px]">
        <p className="text-[#f2a7a7]">
          {failing && failing.failures > 1 ? `${failing.failures} syncs in a row failed, since ${ago(failing.since)}` : `Last sync failed ${s.last_sync_at ? ago(s.last_sync_at) : ""}`} · {schedule}
        </p>
        <p className="rounded-lg bg-[#2a1416] px-2.5 py-1.5 break-words text-[#f2a7a7]">{s.last_error}</p>
      </div>
    );
  }

  return (
    <p className="text-[12px] text-subtle">
      {s.last_sync_at ? (
        <>
          <span className="text-done">Synced {ago(s.last_sync_at)}</span>
          {s.last_result && ` · ${s.last_result}`}
          {/* Nothing new this time: what the last sync that found something found stays in sight. */}
          {s.last_change && s.last_change_at !== null && s.last_change !== s.last_result && ` · ${s.last_change} ${ago(s.last_change_at)}`}
        </>
      ) : (
        "Never synced"
      )}{" "}
      · {schedule}
    </p>
  );
}

type Draft = ImportSourceInput & { token: string };

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

const field = (label: string): FormField => ({ label, hint: "", placeholder: "", default: "", required: false, multiline: false, email: false, code: false });

/** A tracker no plugin describes (a connection that waits for one): its form's plain fields. */
const plainTracker = (id: string, label: string): TrackerInfo => ({
  id,
  label,
  issues: "always",
  issue_types: false,
  filters: [],
  pull_requests: false,
  pull_request: "pull request",
  pr_separator: "#",
  webhooks: null,
  address: field("Address"),
  username: null,
  query: field("Query"),
  token: field("Token"),
  pages: null,
});

/** A tracker a new connection can be: one there is a plugin for. */
type Choice = { info: TrackerInfo; ready: boolean };

function blank(info: TrackerInfo, suggestion: ImportSources["suggestion"]): Draft {
  const suggested = suggestion?.tracker === info.id ? suggestion : null;

  return {
    tracker: info.id,
    name: info.label,
    base_url: suggested?.base_url ?? "",
    username: "",
    token: "",
    query: suggested?.repo ?? info.query.default,
    options: { filters: Object.fromEntries(info.filters.flatMap((f) => (f.default ? [[f.key, f.default]] : []))), issues: info.issues !== "never", pull_requests: true },
    target_state: null,
    import_labels: true,
    extra_labels: [],
    poll_minutes: 15,
    enabled: true,
    workflow_rules: [],
    label_map: [],
  };
}

function fromSource(s: ImportSource): Draft {
  return {
    tracker: s.tracker,
    name: s.name,
    base_url: s.base_url,
    username: s.username,
    token: "",
    query: s.query,
    options: s.options,
    target_state: s.target_state,
    import_labels: s.import_labels,
    extra_labels: s.extra_labels,
    poll_minutes: s.poll_minutes,
    enabled: s.enabled,
    workflow_rules: s.workflow_rules,
    label_map: s.label_map,
  };
}

/** A field of the connection's form as its tracker describes it. */
function TrackerField({ id, spec, value, onChange, children }: { id: string; spec: FormField; value: string; onChange: (value: string) => void; children?: ReactNode }) {
  const look = spec.code ? "font-mono text-[12.5px]" : undefined;

  return (
    <Field label={spec.label} htmlFor={id} hint={spec.hint || undefined}>
      {spec.multiline ? (
        <Textarea id={id} required={spec.required} rows={2} value={value} placeholder={spec.placeholder || undefined} onChange={(e) => onChange(e.target.value)} className={look} />
      ) : (
        <Input id={id} type={spec.email ? "email" : "text"} required={spec.required} autoComplete="off" value={value} placeholder={spec.placeholder || undefined} onChange={(e) => onChange(e.target.value)} className={look} />
      )}
      {children}
    </Field>
  );
}

function SourceDialog({
  projectId,
  source,
  suggestion,
  trackers,
  ready,
  others,
  onClose,
}: {
  projectId: string;
  source: ImportSource | "new" | null;
  suggestion: ImportSources["suggestion"];
  /** Every tracker there is a plugin for, on or not. */
  trackers: TrackerInfo[];
  /** Those whose plugin runs and may be used: only these take a new connection. */
  ready: string[];
  /** The project's sources, to warn about importing the same issues twice. */
  others: ImportSource[];
  onClose: () => void;
}) {
  const existing = source && source !== "new" ? source : null;
  const board = useQuery(boardQuery(projectId));
  const save = useSaveSource(projectId);
  const remove = useDeleteSource(projectId);
  const test = useTestSource(projectId);
  const choices: Choice[] = trackers.map((info) => ({ info, ready: ready.includes(info.id) }));

  const first = () => choices.find((c) => c.info.id === suggestion?.tracker) ?? choices.find((c) => c.ready) ?? choices[0];
  const [draft, setDraft] = useState<Draft>(() => blank(first()?.info ?? plainTracker("", ""), suggestion));
  const twin = others.find((o) => o.id !== existing?.id && sameIssues(o, draft));
  const [forgetToken, setForgetToken] = useState(false);
  useEffect(() => {
    if (!source) return;
    setDraft(existing ? fromSource(existing) : blank(first()?.info ?? plainTracker("", ""), suggestion));
    setForgetToken(false);
    save.reset();
    test.reset();
    // Reset only when another source is opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [source]);

  const set = <K extends keyof Draft>(key: K, value: Draft[K]) => setDraft((d) => ({ ...d, [key]: value }));

  const setOption = <K extends keyof Draft["options"]>(key: K, value: Draft["options"][K]) =>
    setDraft((d) => ({ ...d, options: { ...d.options, [key]: value } }));

  const setFilter = (key: string, value: string) => setDraft((d) => ({ ...d, options: { ...d.options, filters: { ...d.options.filters, [key]: value } } }));

  /** The token as sent: a new one, "" to forget the stored one, or left out to keep it. */
  const body = (): ImportSourceInput => {
    const { token, ...kept } = draft;
    // Rules for a workflow deleted since are dropped: their items go to the default one already.
    const rest = { ...kept, workflow_rules: kept.workflow_rules.filter((r) => workflows.some((w) => w.id === r.workflow_id)) };

    if (token.trim()) return { ...rest, token: token.trim() };

    if (forgetToken || !existing) return { ...rest, token: "" };

    return rest;
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate({ ...body(), id: existing?.id }, { onSuccess: onClose });
  };

  const choice = choices.find((c) => c.info.id === draft.tracker);
  const info = choice?.info ?? plainTracker(draft.tracker, trackerLabel(trackers, draft.tracker));
  // A new connection to a tracker whose plugin doesn't run: where to turn it on, in place of the form.
  const off = !existing && !choice?.ready;
  // Rules send items to the project's workflows; the start state applies where a workflow has it.
  const workflows = board.data?.workflows ?? [];
  const main = board.data ? defaultWorkflow(board.data)?.workflow : undefined;
  const initial = main?.initial;

  const states = workflows
    .flatMap((w) => w.workflow.states)
    .filter((st, i, all) => all.findIndex((o) => o.id === st.id) === i);

  return (
    <Dialog open={!!source} onClose={onClose} title={existing ? `Edit ${existing.name}` : "Add a connection"} wide>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {!existing && choices.length === 0 && (
          <p role="alert" className="rounded-xl border border-[#6a4a1c] bg-[#221b10] p-4 text-fg-2">
            Stithy reaches trackers through their plugins, and none is installed. <PluginsHint />
          </p>
        )}
        {!existing && (
          <div role="radiogroup" aria-label="Tracker" className="flex flex-wrap gap-1.5">
            {choices.map((c) => (
              <button
                key={c.info.id}
                type="button"
                role="radio"
                aria-checked={draft.tracker === c.info.id}
                aria-label={c.info.label}
                onClick={() => setDraft({ ...blank(c.info, suggestion), poll_minutes: draft.poll_minutes })}
                className={clsx(
                  "flex min-h-9 flex-1 items-center justify-center gap-1.5 rounded-lg border px-3 whitespace-nowrap max-sm:min-h-11",
                  draft.tracker === c.info.id ? "border-accent bg-accent-soft text-fg" : "border-line-strong bg-surface text-fg-2 hover:bg-surface-2",
                )}
              >
                {c.info.label}
                {!c.ready && <span className="text-[11px] text-subtle">plugin off</span>}
              </button>
            ))}
          </div>
        )}
        {off && (
          <>
            <p role="alert" className="rounded-xl border border-[#6a4a1c] bg-[#221b10] p-4 text-fg-2">
              Stithy reaches {info.label} through its tracker plugin, and none is installed and on. <PluginsHint />
            </p>
            <div className="flex justify-end">
              <Button onClick={onClose}>Cancel</Button>
            </div>
          </>
        )}
        {!off && !!draft.tracker && (
        <div className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Name" htmlFor="src-name">
            <Input id="src-name" value={draft.name} onChange={(e) => set("name", e.target.value)} />
          </Field>
          <TrackerField id="src-url" spec={info.address} value={draft.base_url} onChange={(v) => set("base_url", v)} />
        </div>
        {info.username && <TrackerField id="src-user" spec={info.username} value={draft.username} onChange={(v) => set("username", v)} />}
        <TrackerField id="src-query" spec={info.query} value={draft.query} onChange={(v) => set("query", v)}>
          {twin && <TwinWarning twin={twin} what={jiraProjects(draft.query).length > 0 ? `project ${jiraProjects(draft.query).join(", ")}` : info.pull_requests ? "this repository" : "these issues"} />}
        </TrackerField>
        <Field label={info.token.label} htmlFor="src-token" hint={info.token.hint || undefined}>
          <Input
            id="src-token"
            type="password"
            autoComplete="new-password"
            required={info.token.required && !existing?.has_token}
            value={draft.token}
            onChange={(e) => {
              set("token", e.target.value);
              setForgetToken(false);
            }}
            placeholder={existing?.has_token && !forgetToken ? "Saved. Type a new one to replace it." : ""}
          />
          {existing?.has_token && !draft.token && (
            <label className="flex items-center gap-2 text-[12px] text-muted">
              <input type="checkbox" checked={forgetToken} onChange={(e) => setForgetToken(e.target.checked)} /> Remove the saved token
            </label>
          )}
        </Field>
        {(info.issues === "optional" || info.filters.length > 0 || info.pull_requests) && (
          <fieldset className="flex flex-col gap-3 rounded-xl border border-line px-4 py-3">
            <legend className="px-1 text-subtle">{info.issues === "never" ? `${capital(info.pull_request)}s` : "Issues"}</legend>
            {info.issues === "optional" && (
              <label className="flex items-center gap-2">
                <input type="checkbox" checked={draft.options.issues} onChange={(e) => setOption("issues", e.target.checked)} /> Import issues as tasks
              </label>
            )}
            {draft.options.issues && info.issues !== "never" && info.filters.length > 0 && (
              <div className="grid gap-3 sm:grid-cols-3">
                {info.filters.map((f) => (
                  <Field key={f.key} label={f.label} htmlFor={`src-filter-${f.key}`} hint={f.hint || undefined}>
                    {f.choices.length > 0 ? (
                      <Select id={`src-filter-${f.key}`} value={draft.options.filters[f.key] ?? f.default} onChange={(e) => setFilter(f.key, e.target.value)}>
                        {f.choices.map((c) => (
                          <option key={c.value} value={c.value}>
                            {c.label}
                          </option>
                        ))}
                      </Select>
                    ) : (
                      <Input id={`src-filter-${f.key}`} value={draft.options.filters[f.key] ?? ""} onChange={(e) => setFilter(f.key, e.target.value)} placeholder={f.placeholder} />
                    )}
                  </Field>
                ))}
              </div>
            )}
            {info.pull_requests && (
              <label className="flex items-center gap-2">
                <input type="checkbox" checked={draft.options.pull_requests} onChange={(e) => setOption("pull_requests", e.target.checked)} />
                Link {info.pull_request}s of task branches
              </label>
            )}
          </fieldset>
        )}
        <div className="grid gap-4 sm:grid-cols-2">
          <Field
            label="New tasks start in"
            htmlFor="src-target"
            hint={workflows.length > 1 ? "In a workflow without this state, tasks start at its beginning." : undefined}
          >
            <Select id="src-target" value={draft.target_state ?? ""} onChange={(e) => set("target_state", e.target.value || null)}>
              <option value="">{states.find((s) => s.id === initial)?.name ?? "The first state"} (workflow start)</option>
              {states
                .filter((s) => s.id !== initial)
                .map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
            </Select>
          </Field>
          <Field label="Sync" htmlFor="src-poll">
            <Select id="src-poll" value={draft.poll_minutes} onChange={(e) => set("poll_minutes", Number(e.target.value))}>
              {pollChoices.map((c) => (
                <option key={c.value} value={c.value}>
                  {c.label}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        {workflows.length > 1 && (
          <WorkflowRules rules={draft.workflow_rules} workflows={workflows} issueTypes={info.issue_types} onChange={(r) => set("workflow_rules", r)} />
        )}
        {existing && <SourcePeople projectId={projectId} source={existing} />}
        {existing && info.webhooks && <SourceWebhook source={existing} place={info.webhooks} />}
        <Field label="Labels for imported tasks" htmlFor="src-extra" hint="Added to every task from this connection.">
          <LabelEditor id="src-extra" value={draft.extra_labels} onChange={(l) => set("extra_labels", l)} />
        </Field>
        <div className="flex flex-col gap-2">
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={draft.import_labels} onChange={(e) => set("import_labels", e.target.checked)} /> Copy the
            tracker's labels to the tasks
          </label>
          {draft.import_labels && <LabelMap map={draft.label_map} issueTypes={info.issue_types} onChange={(m) => set("label_map", m)} />}
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={draft.enabled} onChange={(e) => set("enabled", e.target.checked)} /> Enabled
          </label>
        </div>

        <DialogFooter>
        {test.data && (
          <p
            role="status"
            className={clsx("rounded-lg px-3 py-2 break-words", test.data.ok ? "bg-[#12261b] text-[#9be3b9]" : "bg-[#2a1416] text-[#f2a7a7]")}
          >
            {test.data.message}
          </p>
        )}
        <ErrorText error={save.error ?? test.error ?? remove.error} />
        <div className="flex flex-wrap gap-2">
          {existing && (
            <Button
              variant="danger"
              onClick={async () =>
                (await ask({ title: `Remove ${existing.name}?`, text: "Tasks it imported stay.", confirm: "Remove", danger: true })) && remove.mutate(existing.id, { onSuccess: onClose })
              }
            >
              <Trash2 size={14} aria-hidden="true" /> Remove
            </Button>
          )}
          <Button onClick={() => test.mutate({ ...body(), source_id: existing?.id })} disabled={test.isPending} className="mr-auto">
            {test.isPending ? "Testing…" : "Test connection"}
          </Button>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={save.isPending} className="max-sm:order-first max-sm:w-full">
            {existing ? "Save" : "Connect"}
          </Button>
        </div>
        </DialogFooter>
        </div>
        )}
      </form>
    </Dialog>
  );
}

/** "acme/todo-cli" from "https://github.com/acme/todo-cli.git" or " Acme/Todo-CLI ". */
const repoKey = (query: string) =>
  query
    .trim()
    .toLowerCase()
    .replace(/^[a-z]+:\/\/[^/]+\//, "")
    .replace(/\.git$|\/+$/g, "");

/** The Jira projects a JQL query names: `project = ENG`, `project in (ENG, OPS)`. */
function jiraProjects(jql: string): string[] {
  const m = /\bproject\s*(?:=\s*"?([\w-]+)"?|in\s*\(([^)]*)\))/i.exec(jql);

  if (!m) return [];

  return (m[1] ?? m[2] ?? "").split(",").map((p) => p.trim().replace(/"/g, "").toUpperCase()).filter(Boolean);
}

/** Whether two connections would import the same issues: the same repository, or a Jira project both name. */
function sameIssues(a: ImportSource, b: { tracker: string; base_url: string; query: string }): boolean {
  const host = (url: string) => url.trim().replace(/\/+$/, "");
  // An empty address is the tracker's usual one: it may be the other's.
  const sameHost = !host(a.base_url) || !host(b.base_url) || host(a.base_url) === host(b.base_url);

  if (a.tracker !== b.tracker || !sameHost || !b.query.trim()) return false;
  const theirs = jiraProjects(a.query);

  return repoKey(a.query) === repoKey(b.query) || jiraProjects(b.query).some((p) => theirs.includes(p));
}

/** Another source of the project imports these issues already. */
function TwinWarning({ twin, what }: { twin: ImportSource; what: string }) {
  return (
    <p role="status" className="text-[12px] text-waiting">
      “{twin.name}” imports from {what} already: an issue both find stays the task it made, and isn&apos;t imported again.
    </p>
  );
}

const matchedHow: Record<MatchedBy, string> = {
  email: "matched by email",
  login: "matched by login",
  name: "matched by name",
  hand: "set by hand",
};

/**
 * Who the tracker's people (assignees, comment authors) are here, so its
 * assignees become the tasks'. Matched by email, login or name; set by hand
 * where that fails. Shown once the project has several people.
 */
function SourcePeople({ projectId, source }: { projectId: string; source: ImportSource }) {
  const people = usePeople(projectId);
  const seen = useQuery({ ...importPeopleQuery(source.id), enabled: !!people });
  const map = useMapImportPerson(source.id);

  if (!people) return null;
  const AUTO = "auto";

  const options = [
    ...people.map((p) => ({ value: p.id, label: displayName(p), description: p.display_name ? p.username : undefined })),
    { value: "", label: "Nobody" },
    { value: AUTO, label: "Match automatically", description: "By email, login or name, as syncs do" },
  ];

  return (
    <section aria-label="People" className="flex flex-col gap-2">
      <h3 className="text-subtle">People</h3>
      <p className="text-[12px] text-subtle">
        Who the tracker's people are here: tasks follow the tracker's assignee. Changes apply at once.
      </p>
      {seen.data?.length === 0 && <p className="text-[13px] text-muted">Nobody yet: a sync lists the assignees and commenters it sees.</p>}
      <ul className="flex flex-col overflow-hidden rounded-xl border border-line">
        {seen.data?.map((p) => (
          <li
            key={p.external_id}
            aria-label={p.name}
            className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-line px-3 py-2 last:border-b-0"
          >
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="truncate">{p.name}</span>
              <span className="truncate text-[12px] text-subtle">
                {[p.login && p.login !== p.name ? p.login : null, p.matched_by ? matchedHow[p.matched_by] : "not matched"]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            </span>
            <div className="w-48 max-sm:w-full">
              <Dropdown
                value={p.user_id ?? ""}
                options={p.matched_by === "hand" ? options : options.filter((o) => o.value !== AUTO)}
                onChange={(v) => map.mutate({ person: p.external_id, userId: v === AUTO ? null : v || null, auto: v === AUTO })}
                disabled={map.isPending}
                heading={`${p.name} is`}
                aria-label={`Who ${p.name} is`}
              />
            </div>
          </li>
        ))}
      </ul>
      <ErrorText error={map.error} />
    </section>
  );
}

/** New names for the tracker's labels (and, for Jira, labels for issue types). */
function LabelMap({ map, issueTypes, onChange }: { map: LabelRename[]; issueTypes: boolean; onChange: (map: LabelRename[]) => void }) {
  const update = (i: number, entry: Partial<LabelRename>) => onChange(map.map((r, j) => (j === i ? { ...r, ...entry } : r)));

  return (
    <fieldset className="ml-6 flex flex-col gap-2">
      <legend className="mb-1 text-[13px] font-medium text-fg-2">Rename labels</legend>
      <p className="text-[12px] text-subtle">
        {issueTypes
          ? "A tracker's label under another name here, e.g. Backend as area::backend; an issue type can give a label too, e.g. Story as type::story. Leave the new name empty to leave a label out."
          : "A tracker's label under another name here, e.g. bug as type::bug. Leave the new name empty to leave a label out."}{" "}
        Tasks imported already follow at the next sync, unless their labels were changed here.
      </p>
      {map.map((r, i) => (
        <div
          key={i}
          role="group"
          aria-label={`Rename ${i + 1}`}
          className={clsx(
            "grid items-center gap-2",
            issueTypes
              ? "grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] sm:grid-cols-[10rem_minmax(0,1fr)_minmax(0,1fr)_auto]"
              : "grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]",
          )}
        >
          {issueTypes && (
            <div className="max-sm:col-span-3">
              <Select aria-label="What" value={r.field} /* SAFETY: the options are the rule fields. */ onChange={(e) => update(i, { field: e.target.value as RuleField })}>
                <option value="label">The label</option>
                <option value="issue_type">The issue type</option>
              </Select>
            </div>
          )}
          <Input
            aria-label="Tracker's name"
            value={r.from}
            placeholder={r.field === "issue_type" ? "Story" : "Backend"}
            onChange={(e) => update(i, { from: e.target.value })}
            required
          />
          <Input
            aria-label="Label here"
            value={r.to}
            placeholder={r.field === "issue_type" ? "type::story" : "leave out"}
            onChange={(e) => update(i, { to: e.target.value })}
          />
          <button
            type="button"
            aria-label={`Remove rename ${i + 1}`}
            title="Remove the rename"
            onClick={() => onChange(map.filter((_, j) => j !== i))}
            className="grid size-10 place-items-center rounded-lg border border-line-strong text-muted hover:bg-surface-2 hover:text-fg max-sm:size-11"
          >
            <X size={15} aria-hidden="true" />
          </button>
        </div>
      ))}
      <div>
        <Button onClick={() => onChange([...map, { field: "label", from: "", to: "" }])}>Add rename</Button>
      </div>
    </fieldset>
  );
}

/** Which workflow imported items go to: the first matching rule's, else the default one. */
function WorkflowRules({
  rules,
  workflows,
  issueTypes,
  onChange,
}: {
  rules: WorkflowRule[];
  workflows: ProjectWorkflow[];
  issueTypes: boolean;
  onChange: (rules: WorkflowRule[]) => void;
}) {
  const fallback = workflows.find((w) => w.is_default) ?? workflows[0];
  const others = workflows.filter((w) => w.id !== fallback?.id);
  const update = (i: number, rule: Partial<WorkflowRule>) => onChange(rules.map((r, j) => (j === i ? { ...r, ...rule } : r)));

  const add = () =>
    onChange([...rules, { field: issueTypes ? "issue_type" : "label", value: "", workflow_id: (others[0] ?? fallback)!.id }]);

  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 text-[13px] font-medium text-fg-2">Workflow for imported tasks</legend>
      <p className="text-[12px] text-subtle">
        The first rule that matches picks the workflow. Without a match, tasks go to {fallback?.workflow.name ?? "the default"}.
      </p>
      {rules.map((r, i) => (
        <div
          key={i}
          role="group"
          aria-label={`Rule ${i + 1}`}
          className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] items-center gap-2 sm:grid-cols-[10rem_minmax(0,1fr)_minmax(0,12rem)_auto]"
        >
          <Select aria-label="Field" value={r.field} /* SAFETY: the options are the rule fields. */ onChange={(e) => update(i, { field: e.target.value as RuleField })}>
            {issueTypes && <option value="issue_type">Issue type is</option>}
            <option value="label">Has the label</option>
          </Select>
          <Input
            aria-label="Value"
            value={r.value}
            placeholder={r.field === "issue_type" ? "Bug" : "frontend"}
            onChange={(e) => update(i, { value: e.target.value })}
            required
          />
          <div className="max-sm:order-last max-sm:col-span-3">
            <Select aria-label="Workflow" value={r.workflow_id} onChange={(e) => update(i, { workflow_id: e.target.value })}>
              {workflows.map((w) => (
                <option key={w.id} value={w.id}>
                  {`→ ${w.workflow.name}${w.is_default ? " (default)" : ""}`}
                </option>
              ))}
            </Select>
          </div>
          <button
            type="button"
            aria-label={`Remove rule ${i + 1}`}
            title="Remove the rule"
            onClick={() => onChange(rules.filter((_, j) => j !== i))}
            className="grid size-10 place-items-center rounded-lg border border-line-strong text-muted hover:bg-surface-2 hover:text-fg max-sm:size-11"
          >
            <X size={15} aria-hidden="true" />
          </button>
        </div>
      ))}
      <div>
        <Button onClick={add}>Add rule</Button>
      </div>
    </fieldset>
  );
}
