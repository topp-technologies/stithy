import { useState } from "react";
import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Download, FileClock, Plus, ShieldCheck, X } from "lucide-react";

import { api } from "@/api";
import { sessionQuery } from "@/auth";
import { BackButton } from "@/components/BackButton";
import { Button, ErrorText, Input, PageHeader, Select } from "@/components/ui";
import { pluginsQuery, projectsQuery } from "@/queries";
import type { AuditKind } from "@/gen/AuditKind";
import type { PluginAudit } from "@/gen/PluginAudit";
import type { PluginCap } from "@/gen/PluginCap";
import type { PluginPolicy } from "@/gen/PluginPolicy";
import type { PolicySaved } from "@/gen/PolicySaved";
import type { Reach } from "@/gen/Reach";

// The plugin policy and what plugins did: Settings → Plugins → Policy, → Audit.

const policyQuery = queryOptions({
  queryKey: ["plugins", "policy"],
  queryFn: () => api<PluginPolicy>("/plugin-policy"),
});

const auditQuery = (days: number) =>
  queryOptions({
    queryKey: ["plugins", "audit", days],
    queryFn: () => api<PluginAudit>(`/plugin-audit?days=${days}`),
  });

const heading = "font-mono text-[12px] tracking-[0.1em] text-subtle uppercase";

/** In Settings → Plugins, for admins: the policy and the audit. */
export function GovernanceLinks() {
  const link = "inline-flex min-h-9 items-center gap-2 rounded-lg border border-line-strong px-3 text-[13.5px] text-fg-2 hover:bg-surface-2 max-sm:min-h-11";

  return (
    <nav aria-label="The organisation's rules for plugins" className="flex flex-wrap gap-2">
      <Link to="/settings/plugins/policy" className={link}>
        <ShieldCheck size={15} aria-hidden="true" /> Policy
      </Link>
      <Link to="/settings/plugins/audit" className={link}>
        <FileClock size={15} aria-hidden="true" /> What plugins did
      </Link>
    </nav>
  );
}

function AdminsOnly({ title }: { title: string }) {
  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title={title} />
      <p className="p-6 text-subtle">Only admins see this.</p>
    </div>
  );
}

const yesNo = (v: boolean) => (v ? "yes" : "no");

const reaches: Reach[] = ["any", "listed", "no"];

/** Settings → Plugins → Policy. */
export function PluginPolicyPage() {
  const me = useQuery(sessionQuery).data?.user;
  const policy = useQuery({ ...policyQuery, enabled: me?.is_admin === true });
  const navigate = useNavigate();

  if (me && !me.is_admin) return <AdminsOnly title="Plugin policy" />;

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="Plugin policy" leading={<BackButton up={() => void navigate({ to: "/settings/plugins" })} />} />
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-6 p-4 sm:p-6">
        <ErrorText error={policy.error} />
        {policy.data && <PolicyForm initial={policy.data} />}
      </div>
    </div>
  );
}

function PolicyForm({ initial }: { initial: PluginPolicy }) {
  const [p, setP] = useState<PluginPolicy>(initial);
  const [only, setOnly] = useState((initial.only ?? []).join("\n"));
  const [keyName, setKeyName] = useState("");
  const [keyText, setKeyText] = useState("");
  const projects = useQuery(projectsQuery).data ?? [];
  const installed = (useQuery(pluginsQuery).data ?? []).filter((x) => x.owner === undefined && x.catalog !== undefined);
  const [catalog, setCatalog] = useState({ name: "", url: "", key: "" });
  const qc = useQueryClient();

  const save = useMutation({
    mutationFn: (body: PluginPolicy) => api<PolicySaved>("/plugin-policy", { method: "PUT", body }),
    onSuccess: (saved) => {
      // The form stays as it is, with what the server made of it (fingerprints).
      setP(saved.policy);
      qc.setQueryData(policyQuery.queryKey, saved.policy);
      void qc.invalidateQueries({ queryKey: ["plugins"] });
    },
  });

  const cap = (who: "everyone" | "own", change: Partial<PluginCap>) => setP({ ...p, [who]: { ...p[who], ...change } });
  const ids = only.split(/[\s,]+/).filter((x) => x.length > 0);
  const restrictedOf = (id: string) => p.restricted.includes(id);

  const row = (label: string, everyone: React.ReactNode, own: React.ReactNode) => (
    <div className="grid grid-cols-[1fr] gap-x-3 gap-y-1.5 border-t border-line py-2.5 sm:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)] sm:items-center">
      <span className="text-[13.5px] text-fg-2">{label}</span>
      <div className="grid grid-cols-2 gap-2 sm:contents">
        {everyone}
        {own}
      </div>
    </div>
  );

  const bool = (who: "everyone" | "own", field: "private_network" | "change_tasks" | "agents" | "code", label: string) => (
    <Select aria-label={`${label}: ${who === "everyone" ? "for everyone" : "a person's own"}`} value={yesNo(p[who][field])} onChange={(e) => cap(who, { [field]: e.target.value === "yes" })}>
      <option value="yes">Yes</option>
      <option value="no">No</option>
    </Select>
  );

  const reach = (who: "everyone" | "own") => (
    <div className="flex flex-col gap-1.5">
      <Select aria-label={`Reach other sites: ${who === "everyone" ? "for everyone" : "a person's own"}`} value={p[who].reach} onChange={(e) => cap(who, { reach: reaches.find((x) => x === e.target.value) ?? "any" })}>
        <option value="any">What they ask</option>
        <option value="listed">Listed hosts only</option>
        <option value="no">No</option>
      </Select>
      {p[who].reach === "listed" && <Input aria-label={`Hosts: ${who === "everyone" ? "for everyone" : "a person's own"}`} placeholder="deploy.internal, *.example.com" value={p[who].hosts.join(", ")} onChange={(e) => cap(who, { hosts: e.target.value.split(/[\s,]+/).filter((h) => h.length > 0) })} />}
    </div>
  );

  const storage = (who: "everyone" | "own") => {
    const whose = who === "everyone" ? "for everyone" : "a person's own";
    const mib = p[who].storage_mib;

    return (
      <div className="flex flex-col gap-1.5">
        <Select aria-label={`Keep data: ${whose}`} value={mib === undefined ? "asked" : "most"} onChange={(e) => cap(who, { storage_mib: e.target.value === "most" ? 1 : undefined })}>
          <option value="asked">What they ask</option>
          <option value="most">At most…</option>
        </Select>
        {mib !== undefined && (
          <label className="flex items-center gap-2 text-[13px] text-subtle">
            <Input aria-label={`Keep data, MiB: ${whose}`} type="number" min={0} value={mib} onChange={(e) => cap(who, { storage_mib: Math.max(0, Math.floor(Number(e.target.value)) || 0) })} />
            MiB
          </label>
        )}
      </div>
    );
  };

  return (
    <form
      className="flex flex-col gap-6"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate({ ...p, only: p.only ? ids : undefined });
      }}
    >
      <section aria-labelledby="policy-which" className="flex flex-col gap-3">
        <h2 id="policy-which" className={heading}>
          Which plugins
        </h2>
        <label className="flex items-start gap-2.5 text-[14px]">
          <input type="checkbox" checked={p.signed_only} onChange={(e) => setP({ ...p, signed_only: e.target.checked })} className="mt-1 accent-accent" />
          <span>
            Only plugins signed by a key the organisation trusts
            <span className="block text-[13px] text-subtle">
              Sign a package with <code className="font-mono">stithyd plugin sign</code>; the plugins that came with Stithy are trusted.
            </span>
          </span>
        </label>
        <div className="flex flex-col gap-2 pl-6">
          {p.keys.map((k) => (
            <span key={k.key} className="inline-flex w-fit max-w-full items-center gap-2 rounded-full border border-line-strong py-1 pr-1.5 pl-3 text-[13px] text-fg-2">
              <span className="truncate">
                {k.name} · ed25519 · <span className="font-mono">{k.fingerprint || "new"}</span>
              </span>
              <button type="button" aria-label={`Remove the key ${k.name}`} onClick={() => setP({ ...p, keys: p.keys.filter((x) => x.key !== k.key) })} className="grid size-6 place-items-center rounded-full text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-9">
                <X size={13} aria-hidden="true" />
              </button>
            </span>
          ))}
          <div className="flex flex-wrap items-center gap-2">
            <Input aria-label="The key's name" placeholder="platform-team" value={keyName} onChange={(e) => setKeyName(e.target.value)} className="sm:max-w-40" />
            <Input aria-label="The public key" placeholder="Public key, as stithyd plugin key prints it" value={keyText} onChange={(e) => setKeyText(e.target.value)} className="min-w-0 flex-1 font-mono" />
            <Button
              disabled={!keyName.trim() || !keyText.trim()}
              onClick={() => {
                setP({ ...p, keys: [...p.keys, { name: keyName.trim(), key: keyText.trim(), fingerprint: "" }] });
                setKeyName("");
                setKeyText("");
              }}
            >
              <Plus size={14} aria-hidden="true" /> Key
            </Button>
          </div>
        </div>
        <label className="flex items-start gap-2.5 text-[14px]">
          <input type="checkbox" checked={p.only !== undefined} onChange={(e) => setP({ ...p, only: e.target.checked ? ids : undefined })} className="mt-1 accent-accent" />
          Only these plugins (by id), whoever signed them
        </label>
        {p.only !== undefined && <textarea aria-label="The plugins allowed, by id" value={only} onChange={(e) => setOnly(e.target.value)} rows={3} placeholder="task-map, deploy-check" className="ml-6 rounded-lg border border-line-strong bg-surface px-3 py-2 font-mono text-[13px] text-fg" />}
        <label className="flex items-start gap-2.5 text-[14px]">
          <input type="checkbox" checked={p.own_plugins} onChange={(e) => setP({ ...p, own_plugins: e.target.checked })} className="mt-1 accent-accent" />
          People may add plugins for themselves
        </label>
      </section>

      <section aria-labelledby="policy-updates" className="flex flex-col gap-3">
        <h2 id="policy-updates" className={heading}>
          Catalogs and updates
        </h2>
        <p className="text-[13px] text-subtle">The organisation&apos;s catalogs show in the marketplace beside Stithy&apos;s. Each is signed by its key: make one with <code className="font-mono">stithyd plugin key</code>, and sign the catalog with it.</p>
        <ul aria-label="The organisation's catalogs" className="flex flex-col gap-2 empty:hidden">
          {p.catalogs.map((c) => (
            <li key={c.url} className="flex items-center gap-2 rounded-lg border border-line-strong px-3 py-2 text-[13px]">
              <span className="flex min-w-0 flex-1 flex-col">
                <b className="font-semibold">{c.name}</b>
                <span className="truncate text-subtle">
                  {c.url} · <span className="font-mono">{c.fingerprint || "new"}</span>
                </span>
              </span>
              <button type="button" aria-label={`Remove the catalog ${c.name}`} onClick={() => setP({ ...p, catalogs: p.catalogs.filter((x) => x.url !== c.url) })} className="grid size-6 place-items-center rounded-full text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-9">
                <X size={13} aria-hidden="true" />
              </button>
            </li>
          ))}
        </ul>
        <div className="flex flex-wrap items-center gap-2">
          <Input aria-label="The catalog's name" placeholder="Platform team" value={catalog.name} onChange={(e) => setCatalog({ ...catalog, name: e.target.value })} className="sm:max-w-40" />
          <Input aria-label="The catalog's address" placeholder="https://plugins.example.com/stithy" value={catalog.url} onChange={(e) => setCatalog({ ...catalog, url: e.target.value })} className="min-w-0 flex-1 max-sm:basis-full" />
          <Input aria-label="The catalog's key" placeholder="Its public key" value={catalog.key} onChange={(e) => setCatalog({ ...catalog, key: e.target.value })} className="min-w-0 flex-1 font-mono max-sm:basis-full" />
          <Button
            disabled={!catalog.name.trim() || !catalog.url.trim() || !catalog.key.trim()}
            onClick={() => {
              setP({ ...p, catalogs: [...p.catalogs, { name: catalog.name.trim(), url: catalog.url.trim(), key: catalog.key.trim(), fingerprint: "" }] });
              setCatalog({ name: "", url: "", key: "" });
            }}
          >
            <Plus size={14} aria-hidden="true" /> Catalog
          </Button>
        </div>
        <label className="flex items-start gap-2.5 text-[14px]">
          <input type="checkbox" checked={p.approve_updates} onChange={(e) => setP({ ...p, approve_updates: e.target.checked })} className="mt-1 accent-accent" />
          <span>
            An admin approves each update
            <span className="block text-[13px] text-subtle">Otherwise plugins update by themselves, unless a version asks for more or is a new major one. Waiting updates are in the marketplace, under Updates.</span>
          </span>
        </label>
        {installed.length > 0 && (
          <fieldset className="flex flex-col gap-1">
            <legend className="mb-1 text-[14px]">Pinned to their version (updated only by hand)</legend>
            <div className="grid gap-x-4 sm:grid-cols-2">
              {installed.map((x) => (
                <label key={x.manifest.id} className="flex min-h-9 items-center gap-2.5 text-[14px]">
                  <input type="checkbox" aria-label={`Pin ${x.manifest.name}`} checked={p.pinned.includes(x.manifest.id)} onChange={(e) => setP({ ...p, pinned: e.target.checked ? [...p.pinned, x.manifest.id] : p.pinned.filter((id) => id !== x.manifest.id) })} className="accent-accent" />
                  {x.manifest.name} <span className="text-[12.5px] text-subtle">{x.manifest.version}</span>
                </label>
              ))}
            </div>
          </fieldset>
        )}
      </section>

      <section aria-labelledby="policy-caps" className="flex flex-col">
        <h2 id="policy-caps" className={`mb-2 ${heading}`}>
          What they may be allowed
        </h2>
        <div className="grid grid-cols-2 gap-2 pb-1.5 text-[12px] text-subtle sm:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)]">
          <span className="hidden sm:block" />
          <span>For everyone</span>
          <span>A person&apos;s own</span>
        </div>
        {row("Reach other sites", reach("everyone"), reach("own"))}
        {row("Private networks", bool("everyone", "private_network", "Private networks"), bool("own", "private_network", "Private networks"))}
        {row("Keep data", storage("everyone"), storage("own"))}
        {row("Change tasks", bool("everyone", "change_tasks", "Change tasks"), bool("own", "change_tasks", "Change tasks"))}
        {row("Start, prompt, stop agents", bool("everyone", "agents", "Start, prompt, stop agents"), bool("own", "agents", "Start, prompt, stop agents"))}
        {row("Change worktrees and code", bool("everyone", "code", "Change worktrees and code"), bool("own", "code", "Change worktrees and code"))}
        {row(
          "Harnesses, trackers, channels, steps, gates",
          <Select aria-label="Harnesses, trackers, channels, steps, gates: for everyone" value={yesNo(p.kinds)} onChange={(e) => setP({ ...p, kinds: e.target.value === "yes" })}>
            <option value="yes">Yes</option>
            <option value="no">No</option>
          </Select>,
          <span className="text-[13px] text-subtle">never a person&apos;s own</span>,
        )}
        <p className="mt-2 text-[13px] text-subtle">A plugin allowed more than this keeps only what the policy allows; what it asks beyond it is told no, and why.</p>
      </section>

      <section aria-labelledby="policy-where" className="flex flex-col gap-2">
        <h2 id="policy-where" className={heading}>
          Where
        </h2>
        <p className="text-[13px] text-subtle">Projects marked restricted use only plugins for everyone, never people&apos;s own.</p>
        <div className="flex flex-col gap-1">
          {projects.map((pr) => (
            <label key={pr.id} className="flex min-h-9 items-center gap-2.5 text-[14px]">
              <input type="checkbox" checked={restrictedOf(pr.id)} onChange={(e) => setP({ ...p, restricted: e.target.checked ? [...p.restricted, pr.id] : p.restricted.filter((x) => x !== pr.id) })} className="accent-accent" />
              {pr.name}
            </label>
          ))}
        </div>
      </section>

      <ErrorText error={save.error} />
      {save.data && (
        <p role="status" className="text-[13.5px] text-working">
          Saved.{save.data.turned_off.length > 0 && ` Turned off, as the policy doesn't allow them: ${save.data.turned_off.join(", ")}.`}
        </p>
      )}
      <div>
        <Button type="submit" variant="primary" disabled={save.isPending} className="max-sm:w-full">
          Save the policy
        </Button>
      </div>
    </form>
  );
}

const kindWords: Record<AuditKind, string> = { change: "change", start: "agents", request: "request", grant: "grant", refused: "refused", tool: "tool", policy: "policy" };

type Shown = "all" | "changes" | "tools" | "requests" | "grants" | "policy" | "reads";

const showns: Shown[] = ["all", "changes", "tools", "requests", "grants", "policy", "reads"];

const shownKinds: Record<Exclude<Shown, "all" | "reads">, AuditKind[]> = {
  changes: ["change", "start", "refused"],
  tools: ["tool"],
  requests: ["request"],
  grants: ["grant"],
  policy: ["policy"],
};

/** Settings → Plugins → What plugins did. */
export function PluginAuditPage() {
  const me = useQuery(sessionQuery).data?.user;
  const [days, setDays] = useState(7);
  const [plugin, setPlugin] = useState("");
  const [person, setPerson] = useState("");
  const [shown, setShown] = useState<Shown>("changes");
  const audit = useQuery({ ...auditQuery(days), enabled: me?.is_admin === true });
  const navigate = useNavigate();

  if (me && !me.is_admin) return <AdminsOnly title="What plugins did" />;

  const data = audit.data;
  const lines = (data?.lines ?? []).filter((l) => (shown === "all" || (shown !== "reads" && shownKinds[shown].includes(l.kind))) && (!plugin || l.plugin === plugin) && (!person || l.actor === person));
  const reads = (data?.reads ?? []).filter((r) => (shown === "all" || shown === "reads") && (!plugin || r.plugin === plugin) && (!person || r.actor === person));
  const plugins = [...new Map([...(data?.lines ?? []), ...(data?.reads ?? [])].flatMap((l) => (l.plugin === undefined ? [] : [[l.plugin, l.plugin_name] as const]))).entries()].sort((a, b) => a[1].localeCompare(b[1]));
  const people = [...new Set([...(data?.lines ?? []), ...(data?.reads ?? [])].map((l) => l.actor))].sort();
  const when = (at: number) => new Date(at * 1000).toLocaleString(undefined, { dateStyle: "short", timeStyle: "short" });
  const tone = (result: string) => (result.startsWith("refused") || result.includes("not allowed") ? "text-[#ff8a80]" : result === "done" || /^2\d\d$/.test(result) ? "text-working" : "text-muted");

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="What plugins did" leading={<BackButton up={() => void navigate({ to: "/settings/plugins" })} />} />
      <div className="mx-auto flex w-full max-w-5xl flex-col gap-3 p-4 sm:p-6">
        <div className="grid grid-cols-2 items-center gap-2 lg:grid-cols-[repeat(4,minmax(0,1fr))_auto]">
          <Select aria-label="Plugin" value={plugin} onChange={(e) => setPlugin(e.target.value)}>
            <option value="">Plugin: any</option>
            {plugins.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </Select>
          <Select aria-label="Person" value={person} onChange={(e) => setPerson(e.target.value)}>
            <option value="">Person: any</option>
            {people.map((a) => (
              <option key={a} value={a}>
                {a}
              </option>
            ))}
          </Select>
          <Select aria-label="What" value={shown} onChange={(e) => setShown(showns.find((x) => x === e.target.value) ?? "changes")}>
            <option value="changes">Changes and refusals</option>
            <option value="requests">Requests to other sites</option>
            <option value="tools">Tools agents called</option>
            <option value="grants">Grants</option>
            <option value="policy">Changes to the policy</option>
            <option value="reads">Reads, per day</option>
            <option value="all">Everything</option>
          </Select>
          <Select aria-label="Since" value={String(days)} onChange={(e) => setDays(Number(e.target.value))}>
            <option value="1">Last day</option>
            <option value="7">Last 7 days</option>
            <option value="30">Last 30 days</option>
            <option value="180">Last 180 days</option>
          </Select>
          <a href={`/api/plugin-audit.csv?days=${days}`} download className="col-span-2 inline-flex min-h-9 items-center justify-center gap-2 rounded-lg lg:col-span-1 border border-line-strong px-3 text-[13.5px] text-fg-2 hover:bg-surface-2 max-sm:min-h-11">
            <Download size={14} aria-hidden="true" /> Export CSV
          </a>
        </div>
        <p className="text-[13px] text-subtle">Kept {data?.keep_days ?? 180} days. Reads are counted per day; every change, agent started, request to another site, grant and refusal is a line.</p>
        <ErrorText error={audit.error} />
        {data && lines.length === 0 && reads.length === 0 && <p className="rounded-xl border border-line bg-surface px-4 py-6 text-center text-[13.5px] text-subtle">Nothing in this time.</p>}
        {lines.length > 0 && (
          <ul aria-label="What plugins did" className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
            {lines.map((l, i) => (
              <li key={`${l.at}-${i}`} className="grid gap-x-3 gap-y-0.5 px-4 py-2.5 text-[13.5px] sm:grid-cols-[7.5rem_minmax(0,1fr)_minmax(0,0.8fr)_minmax(0,2fr)_minmax(0,0.9fr)_minmax(0,1fr)]">
                <span className="text-muted">{when(l.at)}</span>
                <span className="font-medium">{l.plugin_name || "—"}</span>
                <span className="text-fg-2">{l.actor}</span>
                <span className="break-words">
                  <span className="mr-1.5 rounded bg-surface-2 px-1.5 py-0.5 font-mono text-[11px] text-subtle">{kindWords[l.kind]}</span>
                  {l.what}
                </span>
                <span className="text-muted">{l.project}</span>
                <span className={`break-words ${tone(l.result)}`}>{l.result}</span>
              </li>
            ))}
          </ul>
        )}
        {reads.length > 0 && (
          <section aria-labelledby="audit-reads" className="flex flex-col gap-2">
            <h2 id="audit-reads" className={heading}>
              Reads, per day
            </h2>
            <ul className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
              {reads.map((r) => (
                <li key={`${r.day}-${r.plugin}-${r.actor}-${r.project}`} className="flex flex-wrap gap-x-3 px-4 py-2.5 text-[13.5px]">
                  <span className="text-muted">{r.day}</span>
                  <span className="font-medium">{r.plugin_name}</span>
                  <span className="text-fg-2">{r.actor}</span>
                  <span>
                    read {r.count === 1 ? "once" : `${r.count} times`}
                    {r.project && ` in ${r.project}`}
                  </span>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </div>
  );
}
