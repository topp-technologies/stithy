import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useNavigate } from "@tanstack/react-router";
import { Bot, Plus } from "lucide-react";

import type { CollectionPlugin, CollectionView, HarnessId } from "../api";
import { BackButton } from "../components/BackButton";
import { Dialog, DialogFooter } from "../components/Dialog";
import { NoHarness } from "../components/NoHarness";
import { StateDot, stateLabel } from "../components/StateDot";
import { Button, ErrorText, Field, Input, Select, Textarea, timeAgo } from "../components/ui";
import { harnessName, harnessOf, useHarnesses } from "../harness";
import { useStarter } from "../models";
import { collectionsQuery, pluginAccessQuery, sessionsQuery, useDevelopPlugin, useNewCollectionPlugin, useReleasePlugin, useStartPluginSession, useTryPlugin } from "../queries";
import { PluginSessionPage } from "./Session";

const route = getRouteApi("/app/marketplace/develop/$collection/$plugin");
const sessionRoute = getRouteApi("/app/marketplace/develop/$collection/$plugin/sessions/$sessionId");

/** Marketplace → Development → a plugin: its development sessions, everyone's. */
export function PluginDevelopPage() {
  const { collection: collectionId, plugin: pluginId } = route.useParams();
  const collections = useQuery(collectionsQuery);
  const collection = collections.data?.find((c) => c.id === collectionId);
  const plugin = collection?.plugins.find((p) => p.id === pluginId);
  const sessions = useQuery({ ...sessionsQuery(collection?.project_id ?? ""), enabled: !!collection });
  const starter = useStarter();
  const [starting, setStarting] = useState(false);
  const [releasing, setReleasing] = useState(false);
  const navigate = useNavigate();
  const develop = useDevelopPlugin(collectionId, pluginId);
  const trying = useTryPlugin(collectionId, pluginId);
  const manages = useQuery(pluginAccessQuery).data?.manage ?? false;

  if (collections.error) return <ErrorText error={collections.error} />;

  if (!collections.data) return <div className="p-6 text-subtle">Loading…</div>;

  if (!collection || !plugin) {
    return (
      <div className="flex flex-col gap-3 p-6">
        <p className="text-muted">That plugin isn't in a collection you can see.</p>
        <Link to="/marketplace/$category" params={{ category: "develop" }} className="text-accent">
          Back to Development
        </Link>
      </div>
    );
  }

  // Released, and nothing of theirs since: a release would be the same plugin again.
  const nothingNew = !!plugin.released_version && plugin.unreleased === 0;
  const mine = (sessions.data?.sessions ?? []).filter((s) => s.plugin_id === pluginId).sort((a, b) => b.created_at - a.created_at);

  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-5 px-4 py-5 sm:px-6">
      <div className="flex flex-wrap items-start gap-3">
        <BackButton up={() => void navigate({ to: "/marketplace/$category", params: { category: "develop" } })} />
        <div className="flex min-w-56 flex-1 flex-col gap-0.5">
          <h1 className="text-[18px] font-semibold">{plugin.name}</h1>
          <p className="text-[12.5px] break-words text-subtle">
            In {collection.name} · {plugin.released_version ? `released ${plugin.released_version}` : "not released yet"}
            {plugin.developing && ` · ${plugin.unreleased === 0 ? "all of yours released" : plugin.unreleased === 1 ? "1 change of yours not released" : `${plugin.unreleased} changes of yours not released`}`}
          </p>
        </div>
        {collection.writable && (
          <div className="flex gap-2">
            {plugin.developing && (
              <Button onClick={() => setReleasing(true)} disabled={nothingNew} title={nothingNew ? `Nothing changed since ${plugin.released_version ?? ""}` : undefined}>
                Release…
              </Button>
            )}
            <Button variant="primary" onClick={() => setStarting(true)}>
              <Plus size={14} aria-hidden="true" />
              New session
            </Button>
          </div>
        )}
      </div>
      {plugin.description && <p className="text-[13.5px] text-muted">{plugin.problem ?? plugin.description}</p>}
      {plugin.conflict && (
        <p role="alert" className="rounded-lg bg-waiting-soft px-3 py-2 text-[13px] text-[#f5d59a]">
          Teammates&apos; changes conflict with yours in {plugin.conflict.join(", ")}: its agent was asked to merge them. Stithy merges again by itself once it has.
        </p>
      )}
      {!collection.writable && <p className="rounded-lg bg-waiting-soft px-3 py-2 text-[13px] text-[#f5d59a]">The collection's remote doesn't take pushes from its deploy key: give the key write access to develop here.</p>}

      {plugin.developing && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px]">
          <span className="min-w-52 flex-1 text-muted">
            {plugin.live
              ? `You see your working copy wherever its views are (a page is a tab of each project), marked “Development version”; it reloads when it changes. Nobody else sees it${plugin.released_version ? ": stop developing to see the version installed, if it is" : ""}.`
              : plugin.released
                ? "You see what is installed of it, if anything. Your working copy shows only to you, while you develop."
                : "Its views don't show anywhere now: show your working copy to try it."}
          </span>
          <Button disabled={develop.isPending} onClick={() => develop.mutate(!plugin.live)}>
            {plugin.live ? "Stop developing" : "Show your working copy"}
          </Button>
          <ErrorText error={develop.error} />
        </div>
      )}

      {plugin.developing && plugin.server_only && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px]">
          <span className="min-w-52 flex-1 text-muted">
            Only the server runs it, for everyone: {plugin.server_only}.{" "}
            {plugin.trial
              ? `Your working copy is installed on this server to try, by ${plugin.trial.by}, and installed again whenever it changes.`
              : manages
                ? "Try your working copy on this server: it is installed for everyone, and again whenever it changes."
                : "A plugin manager can try it on this server."}
          </span>
          {manages && (
            <Button disabled={trying.isPending} onClick={() => trying.mutate(!plugin.trial)}>
              {plugin.trial ? "Stop trying" : "Try on this server"}
            </Button>
          )}
          {plugin.trial?.problem && <p className="w-full text-[#ffb3ab]">The last install failed: {plugin.trial.problem}</p>}
          <ErrorText error={trying.error} />
        </div>
      )}

      <section className="flex flex-col gap-2">
        <h2 className="text-[11px] tracking-wide text-subtle">SESSIONS</h2>
        {mine.length > 0 ? (
          <ul aria-label={`Sessions of ${plugin.name}`} className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
            {mine.map((s) => (
              <li key={s.id}>
                <Link
                  to="/marketplace/develop/$collection/$plugin/sessions/$sessionId"
                  params={{ collection: collectionId, plugin: pluginId, sessionId: s.id }}
                  className="flex items-center gap-2.5 px-3 py-2.5 text-[13.5px] hover:bg-surface-2"
                >
                  <StateDot state={s.state} />
                  <span className="font-mono text-[12px] text-subtle">#{s.number}</span>
                  <span className="min-w-0 flex-1 truncate">{s.title}</span>
                  <span className="hidden shrink-0 text-[12px] text-subtle sm:inline">
                    {stateLabel[s.state]} · {timeAgo(s.updated_at)}
                    {starter(s.started_by) && ` · ${starter(s.started_by)}`}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        ) : (
          <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">No session yet: start one, and tell its agent what the plugin should do.</p>
        )}
      </section>
      {releasing && <ReleaseDialog collection={collection} plugin={plugin} onClose={() => setReleasing(false)} />}
      {starting && <StartDialog collection={collection} pluginId={pluginId} name={plugin.name} onClose={() => setStarting(false)} />}
    </div>
  );
}

/** A development session's own page, under its plugin. */
export function PluginDevelopSessionPage() {
  const { collection: collectionId } = sessionRoute.useParams();
  const collection = useQuery(collectionsQuery).data?.find((c) => c.id === collectionId);

  if (!collection) return <div className="p-6 text-subtle">Loading…</div>;

  return <PluginSessionPage projectId={collection.project_id} />;
}

function StartDialog({ collection, pluginId, name, onClose }: { collection: CollectionView; pluginId: string; name: string; onClose: () => void }) {
  const harnesses = useHarnesses(collection.project_id);
  const [picked, setHarness] = useState<HarnessId | null>(null);
  const harness = picked ?? harnesses.first;
  const [prompt, setPrompt] = useState("");
  const start = useStartPluginSession(collection.id, pluginId);
  const navigate = useNavigate();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    start.mutate(
      { harness, prompt: prompt.trim() || undefined },
      {
        onSuccess: (session) => {
          onClose();
          void navigate({ to: "/marketplace/develop/$collection/$plugin/sessions/$sessionId", params: { collection: collection.id, plugin: pluginId, sessionId: session.id } });
        },
      },
    );
  };

  return (
    <Dialog open onClose={onClose} title={`Develop ${name}`}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {harnesses.data?.length === 0 && <NoHarness />}
        <Field label="Harness" htmlFor="pd-harness">
          <Select id="pd-harness" value={harness} onChange={(e) => setHarness(harnessOf(e.target.value))}>
            {(harnesses.data ?? []).map((h) => (
              <option key={h.harness} value={h.harness} disabled={!h.installed}>
                {harnessName(h.harness)}
                {h.installed ? "" : " (not installed)"}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="What should it do? (optional)" htmlFor="pd-prompt" hint="Sent as the first message. The agent knows the plugin, its folder and how plugins are written.">
          <Textarea id="pd-prompt" rows={4} value={prompt} onChange={(e) => setPrompt(e.target.value)} placeholder="Show the tasks that wait on a review, oldest first" />
        </Field>
        <ErrorText error={start.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" disabled={start.isPending}>
              <Bot size={14} aria-hidden="true" />
              {start.isPending ? "Starting…" : "Start"}
            </Button>
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

/** Names a new plugin, makes it, and opens its development page. */
export function NewPluginDialog({ collection, onClose }: { collection: CollectionView; onClose: () => void }) {
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const make = useNewCollectionPlugin(collection.id);
  const navigate = useNavigate();

  return (
    <Dialog open onClose={onClose} title={`New plugin in ${collection.name}`}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          make.mutate({ name, description: description.trim() || undefined }, {
            onSuccess: (made) => {
              onClose();
              void navigate({ to: "/marketplace/develop/$collection/$plugin", params: { collection: collection.id, plugin: made.id } });
            },
          });
        }}
      >
        <Field label="Name" htmlFor="plugin-name" hint="What people see: “Review queue”, “Release notes”. It starts as a page with a view; an agent makes it what you want.">
          <Input id="plugin-name" value={name} onChange={(e) => setName(e.target.value)} autoFocus required maxLength={60} />
        </Field>
        <Field label="What it does (optional)" htmlFor="plugin-description" hint="A sentence, shown in the marketplace. Its agent can write it later too.">
          <Input id="plugin-description" value={description} onChange={(e) => setDescription(e.target.value)} placeholder="Shows the tasks that wait on a review, oldest first" maxLength={200} />
        </Field>
        <ErrorText error={make.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" disabled={!name.trim() || make.isPending}>
              {make.isPending ? "Making…" : "Make it"}
            </Button>
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

/** What a new plugin's description says after its name until someone writes one (PLACEHOLDER in crates/stithyd/src/services/collections/dev.rs). */
const PLACEHOLDER = ": what it does, in a sentence.";

/** The next version: one step up from the released one (`patch`, `minor`, `major`). */
export function nextVersion(released: string, step: "patch" | "minor" | "major"): string {
  const [major = 0, minor = 0, patch = 0] = released.split(".").map((n) => Number.parseInt(n, 10) || 0);

  if (step === "major") return `${major + 1}.0.0`;

  if (step === "minor") return `${major}.${minor + 1}.0`;

  return `${major}.${minor}.${patch + 1}`;
}

const STEPS = [
  { step: "patch", label: "Fix", hint: "it works better, as it did" },
  { step: "minor", label: "Addition", hint: "it does more" },
  { step: "major", label: "Big change", hint: "it works differently, or asks for more" },
] as const;

/** Releases the person's working copy: a version, notes, and where it goes. */
function ReleaseDialog({ collection, plugin, onClose }: { collection: CollectionView; plugin: CollectionPlugin; onClose: () => void }) {
  const first = !plugin.released_version;
  const [version, setVersion] = useState(first ? plugin.version : nextVersion(plugin.released_version ?? "0.0.0", "patch"));
  const [notes, setNotes] = useState("");
  const release = useReleasePlugin(collection.id, plugin.id);

  if (release.data) {
    return (
      <Dialog open onClose={onClose} title={`${plugin.name} ${release.data.version} is released`}>
        <div className="flex flex-col gap-4 text-[13.5px]">
          <p>
            Tagged {release.data.tag} on the collection&apos;s main branch and put in its catalog
            {release.data.pushed ? ", pushed to its remote" : ""}.{release.data.installed ? " The version installed here is updated." : ""} {collection.owner_id ? " You can install it from the marketplace." : ` Everyone who reaches ${collection.name} can install it from the marketplace.`}
          </p>
          <DialogFooter>
            <div className="flex justify-end">
              <Button variant="primary" onClick={onClose}>
                Done
              </Button>
            </div>
          </DialogFooter>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog open onClose={onClose} title={`Release ${plugin.name}`}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          release.mutate({ version: version.trim(), notes: notes.trim() || undefined });
        }}
      >
        {!first && (
          <div role="radiogroup" aria-label="What changed" className="flex flex-col gap-1.5">
            {STEPS.map((s) => {
              const next = nextVersion(plugin.released_version ?? "0.0.0", s.step);

              return (
                <label key={s.step} className="flex items-baseline gap-2 text-[13.5px]">
                  <input type="radio" name="release-step" checked={version === next} onChange={() => setVersion(next)} />
                  <span>
                    {s.label} <span className="font-mono text-[12px] text-subtle">{next}</span> <span className="text-subtle">· {s.hint}</span>
                  </span>
                </label>
              );
            })}
          </div>
        )}
        <Field label="Version" htmlFor="release-version" hint={first ? "Its first version." : `Released last: ${plugin.released_version}.`}>
          <Input id="release-version" value={version} onChange={(e) => setVersion(e.target.value)} required />
        </Field>
        {plugin.description.endsWith(PLACEHOLDER) && (
          <p className="rounded-lg bg-waiting-soft px-3 py-2 text-[13px] text-[#f5d59a]">
            Its description still says “{plugin.description}”, which the marketplace shows: have its agent write what it does first.
          </p>
        )}
        <Field label="What changed (optional)" htmlFor="release-notes" hint="Shown to those who update.">
          <Textarea id="release-notes" rows={3} value={notes} onChange={(e) => setNotes(e.target.value)} />
        </Field>
        <p className="text-[13px] text-subtle">
          {collection.owner_id ? "Your working copy" : "Your branch, with teammates’ changes merged in,"} becomes the collection&apos;s main branch at this version; it is tagged and put in the collection&apos;s catalog{collection.remote ? ", then pushed" : ""}.
        </p>
        <ErrorText error={release.error} />
        <DialogFooter>
          <div className="flex justify-end gap-2">
            <Button type="button" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" disabled={!version.trim() || release.isPending}>
              {release.isPending ? "Releasing…" : `Release ${version.trim()}`}
            </Button>
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}
