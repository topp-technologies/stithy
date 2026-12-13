import { useRef, useState } from "react";
import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Upload, X } from "lucide-react";

import { api, installPlugin, type Permissions, type PluginInfo } from "@/api";
import { sessionQuery } from "@/auth";
import { ask } from "@/components/Confirm";
import { Dialog, DialogFooter } from "@/components/Dialog";
import { MoreMenu } from "@/components/MoreMenu";
import { Button, ErrorText } from "@/components/ui";
import { GrantDialog, ViewChip, morePermissions, permissionWords, toolName } from "@/pages/Plugins";
import { projectsQuery } from "@/queries";
import { displayName, usersQuery } from "@/users";
import type { MyPlugins } from "@/gen/MyPlugins";
import type { OwnPlugin } from "@/gen/OwnPlugin";
import type { PeoplesPlugin } from "@/gen/PeoplesPlugin";
import type { PluginGroups } from "@/gen/PluginGroups";
import type { PluginManagers } from "@/gen/PluginManagers";
import type { PluginManagersChange } from "@/gen/PluginManagersChange";
import type { ShareSave } from "@/gen/ShareSave";
import type { UseSave } from "@/gen/UseSave";
import { groupsQuery, scopeOf, scopeValue } from "./LibraryScope";

// Plugins for a team: people's own plugins, and who manages plugins for everyone.

const myPluginsQuery = queryOptions({
  queryKey: ["plugins", "mine"],
  queryFn: () => api<MyPlugins>("/my-plugins"),
});

const managersQuery = queryOptions({
  queryKey: ["plugins", "managers"],
  queryFn: () => api<PluginManagers>("/plugin-managers"),
});

const peoplesQuery = queryOptions({
  queryKey: ["plugins", "people"],
  queryFn: () => api<PeoplesPlugin[]>("/plugins/people"),
});

const enc = encodeURIComponent;

const heading = "font-mono text-[12px] tracking-[0.1em] text-subtle uppercase";

/** What a plugin brings, for "On this server". */
const bringsWords = new Map([
  ["harness", "Harness"],
  ["tracker", "Tracker"],
  ["channel", "Notification channel"],
  ["steps", "Steps and gates"],
  ["tools", "Tools for agents"],
  ["views", "Views"],
]);

/** Who an entry is shared with, in words: "everyone", "Platform". */
const withWords = (own: OwnPlugin) => (!own.share ? "" : own.share.entry.scope.group || own.share.entry.scope.project ? own.share.entry.scope_name : "everyone");

/** Settings → Plugins, first: one's own plugins; for those who don't manage plugins, also what is on the server for all. */
export function MyPluginsSection({ manage }: { manage: boolean }) {
  const mine = useQuery(myPluginsQuery);
  const qc = useQueryClient();
  const file = useRef<HTMLInputElement>(null);
  const [turningOn, setTurningOn] = useState<string | null>(null);
  const [sharing, setSharing] = useState<string | null>(null);
  const changed = () => qc.invalidateQueries({ queryKey: ["plugins"] });

  const add = useMutation({
    mutationFn: (f: Blob) => installPlugin<OwnPlugin>(f, "/my-plugins"),
    onSuccess: (own) => {
      void changed();

      // What it asks is shown at once, to turn it on; an update only when it asks for more.
      if (!own.used || own.asks_more) setTurningOn(own.plugin.manifest.id);
    },
  });

  const turnOn = useMutation({
    mutationFn: ({ id, ...body }: UseSave & { id: string }) => api<OwnPlugin>(`/my-plugins/${enc(id)}/use`, { method: "PUT", body }),
    onSuccess: () => {
      void changed();
      setTurningOn(null);
    },
  });

  const turnOff = useMutation({
    mutationFn: (id: string) => api<null>(`/my-plugins/${enc(id)}/use`, { method: "DELETE" }),
    onSuccess: () => void changed(),
  });

  const remove = useMutation({
    mutationFn: (id: string) => api<null>(`/my-plugins/${enc(id)}`, { method: "DELETE" }),
    onSuccess: () => void changed(),
  });

  const own = mine.data?.own ?? [];
  const shared = mine.data?.shared ?? [];
  const server = mine.data?.server ?? [];
  const open = [...own, ...shared].find((o) => o.plugin.manifest.id === turningOn);
  const share = own.find((o) => o.plugin.manifest.id === sharing);

  return (
    <div className="flex flex-col gap-6">
      <section aria-labelledby="plugins-mine" className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h2 id="plugins-mine" className={`flex-1 ${heading}`}>
            Your plugins
          </h2>
          <Button variant="primary" disabled={add.isPending} onClick={() => file.current?.click()} className="max-sm:w-full">
            <Upload size={15} aria-hidden="true" />
            {add.isPending ? "Adding…" : "Add a plugin for yourself"}
          </Button>
          <input
            ref={file}
            type="file"
            accept=".stithy"
            aria-label="Your plugin's package"
            className="hidden"
            onChange={(e) => {
              const f = e.target.files?.[0];

              if (f) add.mutate(f);
              e.target.value = "";
            }}
          />
        </div>
        <p className="text-[13px] text-subtle">Views and tools for your agents, seen and used by you alone. They act as you, so they never do more than you could.</p>
        <ErrorText error={add.error ?? mine.error ?? turnOff.error ?? remove.error} onDismiss={add.error ? () => add.reset() : undefined} />
        {own.map((o) => (
          <OwnCard
            key={o.plugin.manifest.id}
            own={o}
            onTurnOn={() => setTurningOn(o.plugin.manifest.id)}
            onTurnOff={() => turnOff.mutate(o.plugin.manifest.id)}
            onShare={() => setSharing(o.plugin.manifest.id)}
            onRemove={async () => {
              if (await ask({ title: `Remove ${o.plugin.manifest.name}?`, text: "It goes for everyone who turned it on, with what it kept for them.", confirm: "Remove", danger: true })) remove.mutate(o.plugin.manifest.id);
            }}
          />
        ))}
        {mine.data && own.length === 0 && <p className="rounded-xl border border-line bg-surface px-4 py-6 text-center text-[13.5px] text-subtle">No plugins of your own yet. Your agents can write one for you: see Writing a plugin in the docs.</p>}
      </section>

      {shared.length > 0 && (
        <section aria-labelledby="plugins-shared" className="flex flex-col gap-2">
          <h2 id="plugins-shared" className={heading}>
            Shared with you
          </h2>
          <p className="text-[13px] text-subtle">Others&apos; plugins, shared through the team library. Turned on, one shows to you alone and acts as you, with what you allow it.</p>
          {shared.map((o) => (
            <OwnCard key={o.plugin.manifest.id} own={o} onTurnOn={() => setTurningOn(o.plugin.manifest.id)} onTurnOff={() => turnOff.mutate(o.plugin.manifest.id)} />
          ))}
        </section>
      )}

      {!manage && server.length > 0 && (
        <section aria-labelledby="plugins-server" className="flex flex-col gap-2">
          <h2 id="plugins-server" className={heading}>
            On this server
          </h2>
          <p className="text-[13px] text-subtle">Installed for everyone by the plugin managers.</p>
          <div className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
            {server.map((p) => (
              <div key={p.id} className="flex flex-wrap items-baseline gap-x-3 gap-y-1 px-4 py-2.5">
                <b className="flex-1 font-medium">{p.name}</b>
                <span className="text-[13px] text-subtle">{p.brings.map((b) => bringsWords.get(b) ?? b).join(" · ")}</span>
              </div>
            ))}
          </div>
        </section>
      )}

      {open && (
        <GrantDialog
          key={`${open.plugin.manifest.id}@${open.plugin.manifest.version}`}
          plugin={open.plugin}
          onClose={() => {
            setTurningOn(null);
            turnOn.reset();
          }}
          own={{
            used: open.used,
            pending: turnOn.isPending,
            error: turnOn.error,
            save: (granted: Permissions, projects: string[] | null) => turnOn.mutate({ id: open.plugin.manifest.id, granted, projects: projects ?? undefined }),
          }}
        />
      )}
      {share && <ShareDialog key={share.plugin.manifest.id} own={share} onClose={() => setSharing(null)} />}
    </div>
  );
}

/** A plugin of one's own (with `onShare` and `onRemove`), or one shared with them. */
function OwnCard({ own, onTurnOn, onTurnOff, onShare, onRemove }: { own: OwnPlugin; onTurnOn: () => void; onTurnOff: () => void; onShare?: () => void; onRemove?: () => void }) {
  const { plugin, used, users, share, asks_more } = own;
  const { manifest } = plugin;
  const off = plugin.state !== "running";
  const yours = onRemove !== undefined;
  const added = used && asks_more ? permissionWords(morePermissions(manifest.permissions, used.asked)) : null;

  return (
    <article aria-label={manifest.name} className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3.5">
      {/* The menu stays beside the title: on a phone the rest wraps, and it alone took a row. */}
      <div className="flex items-start gap-2">
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2.5 gap-y-1">
        <b className="text-[15px]">{manifest.name}</b>
        {off ? <span className="text-[12.5px] text-waiting">● turned off by a plugin manager</span> : used ? <span className="text-[12.5px] text-working">● on</span> : <span className="text-[12.5px] text-subtle">○ off</span>}
        <span className="font-mono text-[12px] text-subtle">{yours ? `${manifest.version} · yours` : `${manifest.version} · by ${share?.entry.author ?? "a former user"} · with ${withWords(own)}`}</span>
        <span className="flex-1" />
        {!off && (!used || added) && (
          <Button variant="primary" onClick={onTurnOn} className="!min-h-8 max-sm:!min-h-11">
            {added ? "Update…" : yours ? "Turn on…" : "Turn on for me…"}
          </Button>
        )}
        {onShare && !off && (
          <Button onClick={onShare} className="!min-h-8 max-sm:!min-h-11">
            Share…
          </Button>
        )}
      </div>
        {(used || onRemove) && (
          <MoreMenu
            label={`More for ${manifest.name}`}
            items={[
              ...(used ? [{ label: "What it may do…", onSelect: onTurnOn }, { label: "Turn off for me", onSelect: onTurnOff }] : []),
              ...(onRemove ? [{ label: "Remove", danger: true, onSelect: onRemove }] : []),
            ]}
          />
        )}
      </div>
      {manifest.description && <p className="text-[13.5px] text-fg-2">{manifest.description}</p>}
      <div className="flex flex-wrap gap-1.5">
        {manifest.views.map((v) => (
          <ViewChip key={`${v.place}.${v.id}`} view={v} />
        ))}
        {manifest.tools.map((t) => (
          <span key={t.name} className="inline-flex items-center rounded-md bg-surface-2 px-2 py-0.5 font-mono text-[12px] text-fg-2">
            {toolName(manifest.id, t.name)}
          </span>
        ))}
      </div>
      {added && (
        <p className="text-[13px] text-waiting">
          An update asks for more: {added}. Until you allow it, it runs with what it had.
          {share?.note && ` What changed: ${share.note}`}
        </p>
      )}
      <p className="text-[13px] text-muted">
        {used ? `May ${permissionWords(used.granted)}` : yours ? `Asks to ${permissionWords(manifest.permissions)}` : `Would ${permissionWords(manifest.permissions)}`}
        {used && (used.projects ? ` · in ${used.projects.length === 1 ? "1 project" : `${used.projects.length} projects`}` : " · in every project you're in")}
        {yours && (share ? ` · shared with ${withWords(own)} (${users === 1 ? "1 person uses it" : `${users} people use it`})` : users > 1 ? ` · on for ${users} people` : " · only you")}
      </p>
    </article>
  );
}

/** Shares one's own plugin through the team library, or its new version; or no longer. */
function ShareDialog({ own, onClose }: { own: OwnPlugin; onClose: () => void }) {
  const { manifest } = own.plugin;
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const groups = (useQuery(groupsQuery).data ?? []).filter((g) => g.mine || admin);
  const projects = useQuery(projectsQuery).data ?? [];
  const [scope, setScope] = useState(own.share ? scopeValue(own.share.entry.scope) : (groups[0] ? `g:${groups[0].id}` : ""));
  const [note, setNote] = useState("");
  const qc = useQueryClient();
  const id = enc(manifest.id);

  const done = () => {
    void qc.invalidateQueries({ queryKey: ["plugins"] });
    void qc.invalidateQueries({ queryKey: ["team-library"] });
    onClose();
  };

  const save = useMutation({
    mutationFn: (body: ShareSave) => api<OwnPlugin>(`/my-plugins/${id}/share`, { method: "PUT", body }),
    onSuccess: done,
  });

  const stop = useMutation({
    mutationFn: () => api<null>(`/my-plugins/${id}/share`, { method: "DELETE" }),
    onSuccess: done,
  });

  const options = [
    ...groups.map((g) => ({ value: `g:${g.id}`, label: g.name, kind: "A group" })),
    ...projects.map((p) => ({ value: `p:${p.id}`, label: p.name, kind: "A project's members" })),
    { value: "", label: "Everyone on this server", kind: "" },
  ];

  return (
    <Dialog open onClose={onClose} title={`Share ${manifest.name}`}>
      <fieldset className="flex flex-col gap-1.5">
        <legend className={`mb-1.5 ${heading}`}>With</legend>
        {options.map((o) => (
          <label key={o.value} className="flex min-h-10 cursor-pointer items-center gap-3 rounded-lg border border-line px-3 py-2 has-[:checked]:border-accent">
            <input type="radio" name="share-scope" value={o.value} checked={scope === o.value} onChange={() => setScope(o.value)} className="accent-accent" />
            <span className="flex-1">{o.label}</span>
            {o.kind && <span className="text-[12px] text-subtle">{o.kind}</span>}
          </label>
        ))}
      </fieldset>
      {own.share && (
        <label className="mt-3 flex flex-col gap-1.5 text-[13px] text-subtle">
          What changed (shown with the update)
          <textarea value={note} onChange={(e) => setNote(e.target.value)} rows={2} maxLength={500} className="rounded-lg border border-line-strong bg-surface px-3 py-2 text-[14px] text-fg" />
        </label>
      )}
      <p className="mt-3 text-[13px] text-subtle">Each of them turns it on for themselves and allows what it asks. A plugin manager can also install it for everyone.</p>
      <ErrorText error={save.error ?? stop.error} />
      <DialogFooter>
        <div className="flex flex-wrap justify-end gap-2">
          {own.share && (
            <Button className="mr-auto" disabled={stop.isPending} onClick={() => stop.mutate()}>
              Stop sharing
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={save.isPending} onClick={() => save.mutate({ scope: scopeOf(scope), note })}>
            {own.share ? "Share again" : "Share"}
          </Button>
        </div>
      </DialogFooter>
    </Dialog>
  );
}

/** Settings → Plugins, for the managers: who manages plugins besides the admins (admins change it). */
export function ManagersSection() {
  const managers = useQuery(managersQuery);
  const users = useQuery(usersQuery).data ?? [];
  const groups = useQuery(groupsQuery).data ?? [];
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const qc = useQueryClient();
  const [picking, setPicking] = useState("");

  const save = useMutation({
    mutationFn: (body: PluginManagersChange) => api<PluginManagers>("/plugin-managers", { method: "PATCH", body }),
    onSuccess: (m) => {
      qc.setQueryData(managersQuery.queryKey, m);
      void qc.invalidateQueries({ queryKey: ["plugins", "access"] });
    },
  });

  const current = managers.data ?? { users: [], groups: [] };

  const userName = (id: string) => {
    const u = users.find((x) => x.id === id);

    return u ? displayName(u) : "a former user";
  };

  const groupName = (id: string) => groups.find((g) => g.id === id)?.name ?? "a removed group";

  const chips = [...current.users.map((id) => ({ key: `u:${id}`, label: userName(id), drop: () => save.mutate({ remove: { users: [id], groups: [] } }) })), ...current.groups.map((id) => ({ key: `g:${id}`, label: `Group · ${groupName(id)}`, drop: () => save.mutate({ remove: { users: [], groups: [id] } }) }))];

  const candidates = [
    ...users.filter((u) => !u.is_admin && !u.disabled && !current.users.includes(u.id)).map((u) => ({ value: `u:${u.id}`, label: displayName(u) })),
    ...groups.filter((g) => !current.groups.includes(g.id)).map((g) => ({ value: `g:${g.id}`, label: `Group · ${g.name}` })),
  ];

  const addPicked = (value: string) => {
    const [kind, id] = [value.slice(0, 1), value.slice(2)];

    if (!id) return;
    save.mutate({ add: kind === "u" ? { users: [id], groups: [] } : { users: [], groups: [id] } });
    setPicking("");
  };

  return (
    <section aria-labelledby="plugins-managers" className="flex flex-col gap-2">
      <h2 id="plugins-managers" className={heading}>
        Who manages plugins
      </h2>
      <p className="text-[13px] text-subtle">Admins, and the people and groups named here: they install plugins for everyone, allow what they ask, choose where they&apos;re used, and may turn off people&apos;s own.</p>
      <div className="flex flex-wrap items-center gap-2">
        {chips.length === 0 && <span className="text-[13px] text-muted">Only the admins.</span>}
        {chips.map((c) => (
          <span key={c.key} className="inline-flex min-h-8 items-center gap-1 rounded-full border border-line-strong py-1 pr-1.5 pl-3 text-[13px] text-fg-2">
            {c.label}
            {admin && (
              <button
                type="button"
                aria-label={`Remove ${c.label}`}
                onClick={async () => {
                  if (await ask({ title: `${c.label} no longer manages plugins?`, text: "What they installed stays. They keep their own plugins, and no longer install for everyone or allow what plugins ask.", confirm: "Remove", danger: true })) c.drop();
                }}
                className="grid size-6 place-items-center rounded-full text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-9">
                <X size={13} aria-hidden="true" />
              </button>
            )}
          </span>
        ))}
        {admin && candidates.length > 0 && (
          <select aria-label="Add a person or group who manages plugins" value={picking} onChange={(e) => addPicked(e.target.value)} className="min-h-8 rounded-full border border-accent/60 bg-accent-soft px-3 text-[13px] font-medium text-accent hover:border-accent max-sm:min-h-11">
            <option value="">+ Person or group</option>
            {candidates.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        )}
      </div>
      <ErrorText error={save.error ?? managers.error} />
    </section>
  );
}

/** Settings → Plugins, for the managers: the plugins people turned on for themselves; never what they show. */
export function PeoplesSection() {
  const peoples = useQuery(peoplesQuery);
  const users = useQuery(usersQuery).data ?? [];
  const qc = useQueryClient();

  const turnOff = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api<null>(`/plugins/${enc(id)}/enabled`, { method: "PUT", body: { enabled } }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["plugins"] }),
  });

  const me = useQuery(sessionQuery).data?.user.id;
  // Not one's own: those are under Your plugins already.
  const list = (peoples.data ?? []).filter(({ plugin }) => plugin.owner !== me);

  const author = (id: string | undefined) => {
    const u = users.find((x) => x.id === id);

    return u ? displayName(u) : "a former user";
  };

  return (
    <section aria-labelledby="plugins-peoples" className="flex flex-col gap-2">
      <h2 id="plugins-peoples" className={heading}>
        People&apos;s own
      </h2>
      <p className="text-[13px] text-subtle">Plugins people added for themselves: views and agent tools acting as them. You see which, and may turn one off for everyone; what they show stays theirs.</p>
      <ErrorText error={peoples.error ?? turnOff.error} />
      {list.length > 0 ? (
        <div className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
          {list.map(({ plugin, users: n }) => {
            const off = plugin.state === "disabled";

            return (
              <div key={plugin.manifest.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2.5">
                {/* Wide enough to read before the rest wraps below it (min-w-0 alone squeezed it to a word per line on a phone). */}
                <span className="min-w-0 flex-1 basis-56 [overflow-wrap:anywhere]">
                  <b className="font-medium">{plugin.manifest.name}</b>{" "}
                  <span className="text-[13px] text-subtle">
                    · by {author(plugin.owner)} · {n === 0 ? "on for nobody" : n === 1 ? "on for 1 person" : `on for ${n} people`}
                    {off && " · turned off"}
                  </span>
                </span>
                <span className="text-[13px] text-subtle">asks to {permissionWords(plugin.manifest.permissions)}</span>
                <Button
                  className="!min-h-8 max-sm:!min-h-11"
                  disabled={turnOff.isPending}
                  onClick={async () => {
                    if (off) turnOff.mutate({ id: plugin.manifest.id, enabled: true });
                    else if (await ask({ title: `Turn ${plugin.manifest.name} off for everyone?`, text: "Those who use it no longer see it or its tools until a plugin manager turns it on again.", confirm: "Turn off", danger: true })) turnOff.mutate({ id: plugin.manifest.id, enabled: false });
                  }}
                >
                  {off ? "Turn on again" : "Turn off…"}
                </Button>
              </div>
            );
          })}
        </div>
      ) : (
        peoples.data && <p className="rounded-xl border border-line bg-surface px-4 py-6 text-center text-[13.5px] text-subtle">{peoples.data.length > list.length ? "Nobody else has added a plugin for themselves yet." : "Nobody has added a plugin for themselves yet."}</p>
      )}
    </section>
  );
}

/** Beside "Used in" on an everyone's plugin with views or tools: which groups' members use them. */
export function UsedBy({ plugin }: { plugin: PluginInfo }) {
  const groups = useQuery(groupsQuery).data ?? [];
  const [open, setOpen] = useState(false);
  const names = plugin.groups?.map((id) => groups.find((g) => g.id === id)?.name ?? "a removed group") ?? [];
  const words = !plugin.groups ? "everyone" : names.length ? names.join(", ") : "nobody";

  return (
    <>
      <button type="button" className="rounded-md border border-line-strong px-2 py-0.5 text-fg-2 hover:bg-surface-2 max-sm:py-2" onClick={() => setOpen(true)}>
        Used by {words}
      </button>
      {open && <UsedByDialog plugin={plugin} onClose={() => setOpen(false)} />}
    </>
  );
}

function UsedByDialog({ plugin, onClose }: { plugin: PluginInfo; onClose: () => void }) {
  const groups = useQuery(groupsQuery).data ?? [];
  const [all, setAll] = useState(!plugin.groups);
  const [picked, setPicked] = useState<string[]>(plugin.groups ?? []);
  const qc = useQueryClient();

  const save = useMutation({
    mutationFn: (body: PluginGroups) => api<PluginInfo>(`/plugins/${enc(plugin.manifest.id)}/groups`, { method: "PUT", body }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["plugins"] });
      onClose();
    },
  });

  return (
    <Dialog open onClose={onClose} title={`Who uses ${plugin.manifest.name}`}>
      <div className="flex flex-col gap-3 text-[13.5px]">
        <fieldset className="flex flex-col gap-1.5">
          <legend className="sr-only">Used by</legend>
          <label className="flex min-h-10 items-center gap-3">
            <input type="radio" name="used-by" checked={all} onChange={() => setAll(true)} className="accent-accent" />
            Everyone
          </label>
          <label className="flex min-h-10 items-center gap-3">
            <input type="radio" name="used-by" checked={!all} onChange={() => setAll(false)} className="accent-accent" />
            Only the members of these groups
          </label>
        </fieldset>
        {!all && (
          <div className="flex flex-col gap-1 pl-7">
            {groups.length === 0 && <p className="text-subtle">No groups yet: an admin makes them in Settings → Users.</p>}
            {groups.map((g) => (
              <label key={g.id} className="flex min-h-9 items-center gap-2.5">
                <input type="checkbox" checked={picked.includes(g.id)} onChange={(e) => setPicked(e.target.checked ? [...picked, g.id] : picked.filter((x) => x !== g.id))} className="accent-accent" />
                {g.name}
              </label>
            ))}
          </div>
        )}
        <p className="text-[13px] text-subtle">
          Its views show only to them, and only their agents get its tools.
          {plugin.manifest.kinds.length > 0 && " Its steps and gates work in the projects it's used in, whoever runs them."}
        </p>
        <ErrorText error={save.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="primary" disabled={save.isPending} onClick={() => save.mutate(all ? {} : { groups: picked })}>
              Save
            </Button>
          </div>
        </DialogFooter>
      </div>
    </Dialog>
  );
}
