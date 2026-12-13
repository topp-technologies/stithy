import { useEffect, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, Navigate, useNavigate } from "@tanstack/react-router";
import { ChevronRight, Settings2, X } from "lucide-react";

import type { HarnessInfo, ModelPolicy } from "../api";
import { sessionQuery } from "../auth";
import { AcpAgents } from "../components/AcpAgents";
import { Agents } from "../components/Agents";
import { SettingsIntro } from "../components/SettingsIntro";
import { BackButton } from "../components/BackButton";
import { ModelPicker } from "../components/ModelPicker";
import { EmailSettings } from "../components/EmailSettings";
import { ModelLocations } from "../components/ModelLocations";
import { NotificationSettings } from "../components/NotificationSettings";
import { PriceSettings } from "../components/PriceSettings";
import { Profiles } from "../components/Profiles";
import { SettingsLinks, rowClass } from "../components/SettingsLinks";
import { getLastProject } from "../lastProject";
import { ErrorText, PageHeader } from "../components/ui";
import { harnessesQuery, modelsQuery, pluginAccessQuery, projectsQuery, prefQuery, systemQuery, useSetPref } from "../queries";
import { harnessName } from "../harness";
import { useMultiUser } from "../system";
import { GovernanceLinks } from "../team/PluginPolicy";
import { ManagersSection, MyPluginsSection, PeoplesSection } from "../team/TeamPlugins";

const sectionTitle = "mt-6 scroll-mt-6 font-mono text-[11px] font-medium tracking-[0.1em] text-subtle first:mt-0";

/** The settings: a short index, each entry a page of its own. */
export function SettingsPage() {
  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="Settings" />
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 p-4 sm:p-6">
        <SettingsLinks />
        <ProjectSettingsLink />
      </div>
    </div>
  );
}

/** The last project's own settings, as a row: a sentence about a "sliders button" made you look for it. */
function ProjectSettingsLink() {
  const projects = useQuery(projectsQuery);
  const last = getLastProject();
  const project = projects.data?.find((p) => p.id === last) ?? projects.data?.[0];

  if (!project) return null;

  return (
    <nav aria-label="Project settings" className="overflow-hidden rounded-xl border border-line bg-surface">
      <Link to="/p/$projectId/settings" params={{ projectId: project.id }} className={rowClass}>
        <Settings2 size={17} aria-hidden="true" />
        <span className="flex-1">
          {project.name} settings <span className="text-subtle">· imports, budget, sandbox, assistant</span>
        </span>
        <ChevronRight size={16} className="text-subtle" aria-hidden="true" />
      </Link>
    </nav>
  );
}

/** One page of the settings, with the way back to the index. */
function SettingsSubPage({ title, children }: { title: string; children: ReactNode }) {
  const navigate = useNavigate();

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title={title} leading={<BackButton up={() => void navigate({ to: "/settings" })} />} />
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 p-4 sm:p-6">{children}</div>
    </div>
  );
}

/** Push on this device, e-mail, and what to hear about per project. */
export function NotificationSettingsPage() {
  return (
    <SettingsSubPage title="Notifications">
      <NotificationSettings />
      <EmailSettings />
    </SettingsSubPage>
  );
}

/**
 * Plugins and the people on this server: one's own and those shared with
 * one, who manages plugins, everyone's own plugins, the policy and what
 * plugins did. Where one person signs in there is nothing of it: what is
 * installed is in the marketplace.
 */
export function PluginSettingsPage() {
  const access = useQuery(pluginAccessQuery);
  const system = useQuery(systemQuery);
  const team = useMultiUser();
  const manage = access.data?.manage ?? false;
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;

  if (system.data && !team) return <Navigate to="/marketplace/$category" params={{ category: "installed" }} replace />;

  return (
    <SettingsSubPage title="Plugins">
      <div className="flex flex-col gap-6">
        <p className="text-[13.5px] text-muted">
          What is installed for everyone is in the{" "}
          <Link to="/marketplace/$category" params={{ category: "installed" }} className="text-accent hover:underline">
            marketplace
          </Link>
          .
        </p>
        {admin && <GovernanceLinks />}
        <MyPluginsSection manage={manage} />
        {manage && <ManagersSection />}
        {manage && <PeoplesSection />}
      </div>
    </SettingsSubPage>
  );
}

/** Everything about the agents sessions start: ready-made ones, profiles, which models, and what they cost. */
export function AgentSettingsPage() {
  const harnesses = useQuery(harnessesQuery);
  const me = useQuery(sessionQuery);

  return (
    <SettingsSubPage title="Agents">
      <h2 id="agents" className={sectionTitle}>AGENTS</h2>
      {me.data && <Agents canEdit={me.data.user.is_admin} />}

      {me.data?.user.is_admin && (
        <>
          <h2 id="acp-agents" className={sectionTitle}>AGENTS WITHOUT A TERMINAL</h2>
          <AcpAgents />
        </>
      )}

      <h2 id="profiles" className={sectionTitle}>PROFILES</h2>
      <Profiles />

      <h2 id="models" className={sectionTitle}>MODELS</h2>
      <SettingsIntro docs="library#profiles-and-models">Which models sessions may use, including those agents and workflows start.</SettingsIntro>
      <ErrorText error={harnesses.error} />
      {harnesses.isPending && <p className="text-[12px] text-muted">Looking for the harnesses…</p>}
      {harnesses.data
        ?.filter((h) => h.installed)
        .map((h) => <ModelLimits key={h.harness} harness={h} />)}
      <ModelLocations />

      <h2 id="usage-limits" className={sectionTitle}>USAGE LIMITS</h2>
      <ContinueAfterLimit />

      <h2 id="prices" className={sectionTitle}>PRICES</h2>
      <PriceSettings />
    </SettingsSubPage>
  );
}

/** The sandbox, the harnesses found and the versions. */
export function SystemSettingsPage() {
  const harnesses = useQuery(harnessesQuery);
  const system = useQuery(systemQuery);
  // What only someone with the server in their hands can do is said to admins; the others are told whom to ask.
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;

  return (
    <SettingsSubPage title="System">
      <ErrorText error={system.error} />
      {system.data && (
        <div className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          <div className="flex flex-wrap items-center gap-3 px-4 py-3">
            <p className="flex-1 font-medium">Sandbox</p>
            {!system.data.sandbox.enabled ? (
              <p className="text-[12px] text-waiting">Off: agents can change and read everything their runner's account can</p>
            ) : (
              <p className="text-[12px] text-muted">
                On{system.data.sandbox.required ? "; agents a runner can't sandbox don't start" : "; where a runner can't sandbox, agents start without it"}
              </p>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-3 px-4 py-3">
            <p className="flex-1 font-medium">Stithy</p>
            <p className="font-mono text-[12px] text-muted">{system.data.version}</p>
          </div>
        </div>
      )}
      <p className="text-[12px] text-subtle">
        Sandboxed agents can change only their worktree and their harness's own settings; your home folder and Stithy's data are hidden.
        Projects can open more (Project settings → Sandbox){admin ? (
          <>
            ; <code className="font-mono text-fg-2">[sandbox]</code> in the daemon config sets the defaults
          </>
        ) : null}
        .
      </p>
      <p className="text-[12px] text-subtle">
        Agents run in tmux on their runner, so you can attach to them over SSH on its machine, as its account: <code className="font-mono text-fg-2">stithyd attach</code>.
      </p>

      <h2 id="harnesses" className={sectionTitle}>HARNESSES</h2>
      <ErrorText error={harnesses.error} />
      {harnesses.isPending && <p className="text-[12px] text-subtle">Looking for the harnesses…</p>}
      {harnesses.data?.filter((h) => !h.descriptor.tutorial_only).map((h) => (
        <div key={h.harness} className="flex flex-wrap items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3">
          <p className="flex-1 font-medium">{harnessName(h.harness)}</p>
          {h.installed ? (
            <p className="text-[12px] text-muted">
              {h.version} · <span className="font-mono">{h.path}</span>
            </p>
          ) : (
            <p className="text-[12px] text-waiting">Not found on the daemon's PATH</p>
          )}
          {h.descriptor.caveat && <p className="basis-full text-[12px] text-subtle">{h.descriptor.caveat}</p>}
        </div>
      ))}
    </SettingsSubPage>
  );
}

/** Whether your agents a usage limit stopped continue on their own once it resets. */
function ContinueAfterLimit() {
  const pref = useQuery(prefQuery<boolean>("continue_after_limit"));
  const save = useSetPref<boolean>("continue_after_limit");
  const stored = pref.data !== false;
  // What was clicked, shown in the same event: the query's data arrives a moment later, and a
  // controlled checkbox would be put back in between. Dropped once the stored value agrees.
  const [clicked, setClicked] = useState<boolean | null>(null);

  useEffect(() => {
    if (clicked === stored && !save.isPending) setClicked(null);
  }, [clicked, stored, save.isPending]);

  if (!pref.isSuccess) return null;

  return (
    <label className="flex items-start gap-2.5 rounded-xl border border-line bg-surface px-4 py-3 text-fg-2">
      <input
        type="checkbox"
        checked={clicked ?? stored}
        // Until it's known: a click then would be undone by what loads.
        disabled={pref.isPending}
        onChange={(e) => {
          setClicked(e.target.checked);
          save.mutate(e.target.checked);
        }}
        className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]"
      />
      <span>
        Continue when the limit resets
        <span className="block text-[12px] text-subtle">
          An agent stopped by its plan's or provider's usage limit carries on by itself at the reset, or tries again every 15 minutes when
          the reset isn't known. Off: it waits for you.
        </span>
      </span>
    </label>
  );
}

function ModelLimits({ harness: h }: { harness: HarnessInfo }) {
  const pref = useQuery(prefQuery<ModelPolicy>("model_policy"));
  const models = useQuery(modelsQuery(h.harness));
  const save = useSetPref<ModelPolicy>("model_policy");
  const policy = pref.data?.[h.harness] ?? {};
  const allowed = policy.allowed ?? [];
  const label = (id: string) => models.data?.find((m) => m.id === id)?.label ?? id;

  if (!pref.isSuccess) return null;

  const update = (next: { allowed: string[]; default: string | null }) => {
    // A default outside the allowed list would be refused at start.
    if (next.default && next.allowed.length && !next.allowed.includes(next.default)) next.default = null;
    save.mutate({ ...pref.data, [h.harness]: next });
  };

  return (
    <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3">
      <p className="font-medium">{harnessName(h.harness)}</p>
      <div className="flex flex-col gap-1.5">
        <p className="text-subtle">Allowed models</p>
        {allowed.length === 0 ? (
          <p className="text-[12px] text-muted">All models are allowed.</p>
        ) : (
          <ul className="flex flex-wrap gap-1.5">
            {allowed.map((m) => (
              <li key={m} className="flex items-center gap-1 rounded-md border border-line-strong bg-surface-2 py-0.5 pr-0.5 pl-2 text-[12px]">
                <span className="font-mono break-all text-fg-2">{label(m)}</span>
                <button
                  type="button"
                  aria-label={`Remove ${label(m)}`}
                  onClick={() => update({ allowed: allowed.filter((a) => a !== m), default: policy.default ?? null })}
                  className="flex size-7 items-center justify-center rounded text-subtle hover:text-fg"
                >
                  <X size={13} aria-hidden="true" />
                </button>
              </li>
            ))}
          </ul>
        )}
        <ModelPicker
          id={`allow-${h.harness}`}
          harness={h.harness}
          value=""
          unrestricted
          placeholder="Add an allowed model…"
          onChange={(m) => m && !allowed.includes(m) && update({ allowed: [...allowed, m], default: policy.default ?? null })}
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={`default-${h.harness}`} className="text-subtle">
          Default model
        </label>
        <ModelPicker
          id={`default-${h.harness}`}
          harness={h.harness}
          value={policy.default ?? ""}
          onChange={(m) => update({ allowed, default: m || null })}
        />
        <p className="text-[12px] text-subtle">
          Used when a session doesn't pick one. Without it, the first allowed model is used, or the harness's own default.
        </p>
      </div>
      <ErrorText error={save.error} />
    </div>
  );
}
