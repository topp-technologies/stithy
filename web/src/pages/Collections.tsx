import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { FolderGit2, Plus } from "lucide-react";

import type { CollectionView, NewPluginCollection } from "../api";
import { sessionQuery } from "../auth";
import { CopyText } from "../components/CopyText";
import { Dialog, DialogFooter } from "../components/Dialog";
import { MoreMenu } from "../components/MoreMenu";
import { Button, ErrorText, Field, Input } from "../components/ui";
import { collectionsQuery, useConnectCollection, useCreateCollection, useRemoveCollection } from "../queries";
import { useMultiUser } from "../system";
import { ScopeSelect, scopeOf } from "../team/LibraryScope";
import { NewPluginDialog } from "./PluginDevelop";

/** Marketplace → Development: the plugin collections someone develops plugins in. */
export function Collections({ query }: { query: string }) {
  const collections = useQuery(collectionsQuery);
  const [making, setMaking] = useState(false);
  const shown = (collections.data ?? []).filter((c) => !query || `${c.name} ${c.plugins.map((p) => `${p.name} ${p.id}`).join(" ")}`.toLowerCase().includes(query));

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <p className="min-w-60 flex-1 text-[13.5px] text-muted">A collection is a git repository of plugins, yours or your team's. Stithy commits, pushes, fetches and tags in it by itself; what you release there reaches every Stithy that connects it.</p>
        <Button variant="primary" onClick={() => setMaking(true)}>
          <Plus size={14} aria-hidden="true" />
          New collection
        </Button>
      </div>
      <ErrorText error={collections.error} />
      {shown.length > 0 ? (
        <ul aria-label="Collections" className="flex flex-col gap-3">
          {shown.map((c) => (
            <CollectionCard key={c.id} collection={c} />
          ))}
        </ul>
      ) : (
        collections.data && <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">{query ? `Nothing here matches “${query}”.` : "No collection yet: make one to develop plugins in."}</p>
      )}
      {making && <NewCollectionDialog onClose={() => setMaking(false)} />}
    </>
  );
}

function CollectionCard({ collection: c }: { collection: CollectionView }) {
  const [connecting, setConnecting] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [making, setMaking] = useState(false);
  const team = useMultiUser();

  return (
    <li aria-label={c.name} className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4">
      <div className="flex items-start gap-3">
        <FolderGit2 size={18} aria-hidden="true" className="mt-0.5 shrink-0 text-accent" />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h2 className="text-[15px] font-semibold">{c.name}</h2>
          <p className="text-[12.5px] break-all text-subtle">
            {team && `${c.scope_name === "Only you" ? "Only for you" : c.scope_name === "Everyone" ? "For everyone" : `For ${c.scope_name}`} · `}
            {c.remote ? c.remote : "On this server alone"}
            {c.remote && !c.writable && " · read only: install its plugins, not develop them"}
          </p>
        </div>
        {c.can_manage && (
          <MoreMenu
            label={`More for ${c.name}`}
            items={[
              { label: c.remote ? "Change the remote…" : "Connect a remote…", onSelect: () => setConnecting(true) },
              { label: "Remove…", onSelect: () => setRemoving(true), danger: true },
            ]}
          />
        )}
      </div>
      {c.plugins.length > 0 ? (
        <ul aria-label={`Plugins in ${c.name}`} className="flex flex-col divide-y divide-line rounded-lg border border-line">
          {c.plugins.map((p) => (
            <li key={p.id}>
              <Link
                to="/marketplace/develop/$collection/$plugin"
                params={{ collection: c.id, plugin: p.id }}
                className="flex flex-wrap items-baseline gap-x-2 px-3 py-2 text-[13.5px] hover:bg-surface-2"
              >
                <span className="font-semibold">{p.name}</span>
                {p.released ? <span className="font-mono text-[12px] text-subtle">{p.version}</span> : <span className="text-[12px] text-subtle">not released yet</span>}
                {p.developing && <span className="rounded bg-accent-soft px-1.5 text-[11.5px] text-[#ffb98a]">developing</span>}
                <span className="min-w-40 flex-1 truncate text-muted">{p.problem ?? p.description}</span>
              </Link>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-[13px] text-subtle">No plugin in it yet.</p>
      )}
      {c.writable && (
        <div>
          <Button onClick={() => setMaking(true)}>
            <Plus size={14} aria-hidden="true" />
            New plugin
          </Button>
        </div>
      )}
      {!c.remote && c.can_manage && (
        <p className="flex flex-wrap items-center gap-2 text-[13px] text-muted">
          <span className="min-w-52 flex-1">Not pushed anywhere: connect a remote to keep it safe and share it with other servers.</span>
          <Button onClick={() => setConnecting(true)}>Connect a remote…</Button>
        </p>
      )}
      {connecting && <ConnectDialog collection={c} onClose={() => setConnecting(false)} />}
      {removing && <RemoveDialog collection={c} onClose={() => setRemoving(false)} />}
      {making && <NewPluginDialog collection={c} onClose={() => setMaking(false)} />}
    </li>
  );
}

function NewCollectionDialog({ onClose }: { onClose: () => void }) {
  const team = useMultiUser();
  const admin = useQuery(sessionQuery).data?.user.is_admin;
  const [name, setName] = useState("");
  const [scope, setScope] = useState("me");
  const create = useCreateCollection();

  return (
    <Dialog open onClose={onClose} title="New collection">
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          const shared = team && scope !== "me";
          const body: NewPluginCollection = shared ? { name, only_me: false, ...scopeOf(scope) } : { name, only_me: true };

          create.mutate(body, { onSuccess: onClose });
        }}
      >
        <Field label="Name" htmlFor="collection-name" hint="What its plugins have in common: “Team tools”, “My views”.">
          <Input id="collection-name" value={name} onChange={(e) => setName(e.target.value)} autoFocus required maxLength={80} />
        </Field>
        {team && (
          <Field label="For" htmlFor="collection-scope">
            <div className="flex flex-col gap-2">
              <label className="flex items-center gap-2 text-[13.5px]">
                <input type="radio" name="collection-for" checked={scope === "me"} onChange={() => setScope("me")} />
                Only you
              </label>
              <label className="flex items-center gap-2 text-[13.5px]">
                <input type="radio" name="collection-for" checked={scope !== "me"} onChange={() => setScope("")} />
                Shared
              </label>
              {scope !== "me" && <ScopeSelect value={scope} onChange={setScope} admin={admin} />}
            </div>
          </Field>
        )}
        <p className="text-[13px] text-subtle">It starts on this server alone; connect a remote afterwards, or join a collection someone made elsewhere.</p>
        <ErrorText error={create.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" disabled={!name.trim() || create.isPending}>
              {create.isPending ? "Making…" : "Make it"}
            </Button>
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

function ConnectDialog({ collection: c, onClose }: { collection: CollectionView; onClose: () => void }) {
  const [url, setUrl] = useState(c.remote ?? "");
  const connect = useConnectCollection(c.id);

  return (
    <Dialog open onClose={onClose} title={`Connect ${c.name}`}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          connect.mutate(url, { onSuccess: onClose });
        }}
      >
        <ol className="flex list-decimal flex-col gap-3 pl-5 text-[13.5px]">
          <li>
            Make a repository on your forge (GitHub, GitLab, Forgejo, Bitbucket): an empty one, or the one a collection already lives in, to join it.
          </li>
          <li>
            <div className="flex flex-col gap-1.5">
              <span>Add this key to it as a deploy key, with write access (without it, its plugins can be installed but not developed here):</span>
              <CopyText text={c.deploy_key} />
            </div>
          </li>
          <li>
            <div className="flex flex-col gap-1.5">
              <label htmlFor="collection-remote">Its SSH address:</label>
              <Input id="collection-remote" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="git@github.com:team/stithy-plugins.git" required />
            </div>
          </li>
        </ol>
        <ErrorText error={connect.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" disabled={!url.trim() || connect.isPending}>
              {connect.isPending ? "Connecting…" : "Connect"}
            </Button>
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

function RemoveDialog({ collection: c, onClose }: { collection: CollectionView; onClose: () => void }) {
  const remove = useRemoveCollection();

  return (
    <Dialog open onClose={onClose} title={`Remove ${c.name}?`}>
      <div className="flex flex-col gap-4 text-[13.5px]">
        <p>
          Its repository on this server goes, with its development sessions. {c.remote ? "The remote keeps everything that was pushed to it." : "It isn't pushed anywhere: what is in it is lost."} Installed plugins stay installed.
        </p>
        <ErrorText error={remove.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="danger" disabled={remove.isPending} onClick={() => remove.mutate(c.id, { onSuccess: onClose })}>
              {remove.isPending ? "Removing…" : "Remove"}
            </Button>
          </div>
        </DialogFooter>
      </div>
    </Dialog>
  );
}
