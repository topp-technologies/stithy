import { createContext, Fragment, useContext, useRef, useState, type DragEvent, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowLeft, BarChart3, Bell, Blocks, Bot, Check, FileText, GitBranch, Hammer, LayoutGrid, Package, Puzzle, RefreshCw, Search, Sparkles, Ticket, Upload, Workflow, Wrench } from "lucide-react";

import type { AddRequest, Manifest, Offer, PluginCategory, PluginInfo, Update } from "../api";
import { BackButton } from "../components/BackButton";
import { Button, ErrorText, PageHeader, Select } from "../components/ui";
import { collectionsQuery, marketplaceQuery, pluginAccessQuery, projectsQuery, pluginRemovalQuery, pluginsQuery, useAddForPeople, useAddToLibrary, useGoBack, useInstallFromCatalog, useInstallPlugin, useRefreshMarketplace, useSkipUpdate } from "../queries";
import { addsOf, GrantDialog, InstalledPlugin, mayGroups, permissionWords, usePluginProblem } from "./Plugins";
import { Dialog, DialogFooter } from "../components/Dialog";
import { ownLibraryQuery, YourLibrary } from "../components/Library";
import { TeamLibrarySection } from "../team/TeamLibrary";
import { useMultiUser } from "../system";
import { Collections } from "./Collections";

/** Asks what an installed plugin may do: held by the page, so it outlives the card that installed it. */
const AllowContext = createContext<(plugin: PluginInfo, install?: () => Promise<PluginInfo>) => void>(() => {});

function AllowHost({ children }: { children: ReactNode }) {
  const [granting, setGranting] = useState<{ plugin: PluginInfo; install?: () => Promise<PluginInfo> } | null>(null);

  return (
    <AllowContext.Provider value={(plugin, install) => setGranting({ plugin, install })}>
      {children}
      {granting && <GrantDialog plugin={granting.plugin} install={granting.install} onClose={() => setGranting(null)} />}
    </AllowContext.Provider>
  );
}

/** What an offer would be once installed, for asking what it may do before it is. */
function offered(offer: Offer, manifest: Manifest): PluginInfo {
  return { manifest, granted: manifest.permissions, state: "needs_grant", catalog: offer.catalog, sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", installed_at: 0, updated_at: 0 };
}

/** The marketplace's categories: what a plugin adds, then what is installed and what waits. */
/** An installed plugin's page in the marketplace: under the catalog it came from, `file` for an uploaded one. */
export const pluginPage = (plugin: { catalog?: string; manifest: { id: string } }) => ({ to: "/marketplace/plugin/$catalog/$pluginId" as const, params: { catalog: plugin.catalog ?? "file", pluginId: plugin.manifest.id } });

export const marketplaceCategories = ["all", "agents", "trackers", "automation", "board", "knowledge", "insight", "notifications", "other", "workflows", "blocks", "installed", "updates", "develop"] as const;

/** Categories of what goes into the library rather than onto the server. */
const libraryCategories: MarketCategory[] = ["workflows", "blocks"];

export type MarketCategory = (typeof marketplaceCategories)[number];

const categoryInfo: Record<MarketCategory, { label: string; about: string; icon: typeof Bot }> = {
  all: { label: "All plugins", about: "Every plugin the catalogs offer. Install shows what a plugin asks to do before anything runs.", icon: Package },
  agents: { label: "Coding agents", about: "The programs agents run in, each in its own account.", icon: Bot },
  trackers: { label: "Trackers", about: "Where projects import issues from and send pull requests' news to.", icon: Ticket },
  automation: { label: "Workflows & automations", about: "Steps and gates for workflows and automations, and what runs them. Stithy's own steps are always there; these add more.", icon: GitBranch },
  board: { label: "Board & tasks", about: "Ways to look at a project's tasks: Whose turn and Table come with Stithy; add others, or replace them.", icon: LayoutGrid },
  knowledge: { label: "Knowledge & tools", about: "What agents know and can call while they work.", icon: Wrench },
  insight: { label: "Costs & insight", about: "What agents spend and use, and how the work goes.", icon: BarChart3 },
  notifications: { label: "Notifications", about: "More ways for people to be told: each picks them under Settings → Notifications.", icon: Bell },
  other: { label: "Other", about: "Plugins of other kinds: pages, views and tools for anything else.", icon: FileText },
  workflows: { label: "Workflows", about: "Whole workflows for your library: use one in any project. The plugins they need are installed with them.", icon: Workflow },
  blocks: { label: "Blocks", about: "Parts of a workflow (planning, a review, a pull request) for your library, to add to any workflow.", icon: Blocks },
  installed: { label: "Installed", about: "What this server has, from the catalogs and from files.", icon: Check },
  updates: { label: "Updates", about: "Newer versions install by themselves, unless they ask for more or are a new major version: those wait here.", icon: RefreshCw },
  develop: { label: "Development", about: "Plugins you and your team develop: collections of them in git repositories, developed with agents and released from here.", icon: Hammer },
};

/** The one category a plugin is listed under: the one it names, or what it brings says (as `category` in docs/plugins.md). */
function categoryOf(m: Manifest): PluginCategory {
  if (m.category) return m.category;

  if (m.harness) return "agents";

  if (m.tracker !== undefined) return "trackers";

  if (m.channel !== undefined) return "notifications";

  if (m.kinds.length > 0 || m.views.some((v) => v.place === "workflow")) return "automation";

  if (m.views.some((v) => v.place === "board")) return "board";

  return m.tools.length > 0 ? "knowledge" : "other";
}

/** Whether a plugin is listed under a category: its own, or All and Installed. */
function inCategory(m: Manifest, category: MarketCategory): boolean {
  if (category === "workflows" || category === "blocks" || category === "develop") return false;

  if (category === "all" || category === "installed" || category === "updates") return true;

  return categoryOf(m) === category;
}

/** `1.10.0` after `1.9.3`. */
function compareVersions(a: string, b: string): number {
  const parts = (v: string) =>
    v
      .replace(/^v/, "")
      .split(/[-+]/)[0]!
      .split(".")
      .map((p) => Number(p) || 0);

  const [x, y] = [parts(a), parts(b)];

  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);

    if (d !== 0) return d;
  }

  return 0;
}

/** A plugin as the marketplace shows it: from a catalog, or uploaded and installed only here. */
type Item = { key: string; catalog?: string; catalogName?: string; manifest: Manifest; offer?: Offer; installed?: PluginInfo };

/** The newest version's manifest of an offer. */
const newestManifest = (o: Offer) => [...o.entry.versions].sort((a, b) => compareVersions(b.version, a.version))[0]?.manifest;

function useItems() {
  const market = useQuery(marketplaceQuery);
  const manage = useQuery(pluginAccessQuery).data?.manage === true;
  const plugins = useQuery({ ...pluginsQuery, enabled: manage });
  const installed = (plugins.data ?? []).filter((p) => p.owner === undefined);
  const names = new Map((market.data?.catalogs ?? []).flatMap((c) => (c.id ? [[c.id, c.name] as const] : [])));

  const fromCatalogs: Item[] = (market.data?.offers ?? []).flatMap((offer) => {
    const manifest = offer.entry.kind === "plugin" ? newestManifest(offer) : undefined;

    return manifest ? [{ key: `${offer.catalog}/${offer.entry.id}`, catalog: offer.catalog, catalogName: names.get(offer.catalog), manifest, offer, installed: installed.find((p) => p.manifest.id === offer.entry.id) }] : [];
  });

  // Uploaded ones no catalog offers.
  const fromFiles: Item[] = installed.filter((p) => !fromCatalogs.some((i) => i.manifest.id === p.manifest.id)).map((p) => ({ key: `file/${p.manifest.id}`, manifest: p.manifest, installed: p }));

  return { market, manage, plugins, items: [...fromCatalogs, ...fromFiles].sort((a, b) => a.manifest.name.localeCompare(b.manifest.name)) };
}

/** Installed here: what a plugin manager sees of it, or what the catalog says (the only way for others, who don't see the plugins' list). */
const isInstalled = (i: Item | undefined) => !!(i?.installed || (i?.offer?.installed && !i.offer.for_people));

const waitWords: Record<NonNullable<Update["waits"]>, string> = {
  major: "A new major version: it may change how it works.",
  asks_more: "It asks to do more than the version installed.",
  pinned: "Pinned to its version by the plugin policy.",
  approval: "The plugin policy has each update approved.",
};

const waitsWords = (u: Update) => (u.waits ? waitWords[u.waits] : "");

/** The marketplace: what the catalogs offer, by what it adds; installing, updates. */
export function MarketplacePage({ category: known, pluginCategory, q, from, back, backLabel }: { category: MarketCategory; pluginCategory?: string; q: string; from?: string; back?: string; backLabel?: string }) {
  const { market, manage, items: all } = useItems();
  // One catalog's only, when picked.
  const sources = (market.data?.catalogs ?? []).flatMap((c) => (c.id ? [{ id: c.id, name: c.name }] : []));
  const items = from ? all.filter((i) => i.catalog === from) : all;
  const offers = (market.data?.offers ?? []).filter((o) => !from || o.catalog === from);
  const navigate = useNavigate();
  const refresh = useRefreshMarketplace();
  // Categories installed plugins add, as `<plugin>.<name>` in the address.
  const added = items.flatMap((i) => (i.installed || i.offer?.installed ? (i.manifest.catalog ?? []).map((c) => ({ key: `${i.manifest.id}.${c.name}`, category: `${i.manifest.id}/${c.name}`, plugin: i.manifest, spec: c })) : []));
  const own = added.find((a) => a.key === pluginCategory);
  const category: MarketCategory = own ? "all" : known;
  const info = own ? { label: own.spec.label, about: own.spec.about } : categoryInfo[category];
  const query = q.trim().toLowerCase();
  const updates = items.filter((i) => i.offer?.update && !i.offer.update.skipped && i.installed);

  const shown = items.filter((i) => {
    if (category === "installed" && !isInstalled(i)) return false;

    if (category === "updates") return updates.includes(i);

    if (!inCategory(i.manifest, category)) return false;

    return !query || `${i.manifest.name} ${i.manifest.description} ${i.manifest.id}`.toLowerCase().includes(query);
  });

  const library = offers.filter((o) => (category === "workflows" ? o.entry.kind === "workflow" : o.entry.kind === "block") && (!query || `${o.entry.name} ${o.entry.description}`.toLowerCase().includes(query)));
  const libraryCount = (c: MarketCategory) => offers.filter((o) => o.entry.kind === (c === "workflows" ? "workflow" : "block")).length;

  const itemsOf = (category: string) => offers.filter((o) => o.entry.kind === "item" && o.entry.category === category);
  const ownItems = own ? itemsOf(own.category).filter((o) => !query || `${o.entry.name} ${o.entry.description}`.toLowerCase().includes(query)) : [];
  const team = useMultiUser();
  const libraryKind = category === "workflows" ? "workflow" : "block";

  const collections = useQuery(collectionsQuery).data ?? [];
  const count = (c: MarketCategory) => (libraryCategories.includes(c) ? libraryCount(c) : c === "updates" ? updates.length : c === "develop" ? collections.length : c === "installed" ? items.filter(isInstalled).length : items.filter((i) => inCategory(i.manifest, c)).length);

  return (
    <AllowHost>
    <div className="flex min-h-full flex-col">
      <PageHeader title="Marketplace" leading={<BackButton up={() => void navigate({ to: "/settings" })} />} />
      <div className="mx-auto flex w-full max-w-6xl gap-6 p-4 max-md:flex-col sm:p-6">
        <nav aria-label="Categories" className="flex shrink-0 gap-1 md:w-56 md:flex-col max-md:-mx-4 max-md:overflow-x-auto max-md:px-4">
          <span className="px-2.5 pb-1 font-mono text-[11px] tracking-[0.1em] text-subtle uppercase max-md:hidden">Add to Stithy</span>
          {marketplaceCategories.map((c) => {
            const { label, icon: Icon } = categoryInfo[c];

            return (
              <Fragment key={c}>
              {c === "develop" && <span className="px-2.5 pt-3 pb-1 font-mono text-[11px] tracking-[0.1em] text-subtle uppercase max-md:hidden">Make your own</span>}
              {c === "workflows" && <span className="px-2.5 pt-3 pb-1 font-mono text-[11px] tracking-[0.1em] text-subtle uppercase max-md:hidden">For workflows</span>}
              {c === "installed" && added.length > 0 && (
                <>
                  <span className="px-2.5 pt-3 pb-1 font-mono text-[11px] tracking-[0.1em] text-subtle uppercase max-md:hidden">From plugins</span>
                  {added.map((a) => (
                    <Link
                      key={a.key}
                      to="/marketplace/$category"
                      params={{ category: a.key }}
                      search={q ? { q } : {}}
                      aria-current={a.key === pluginCategory ? "page" : undefined}
                      className={clsx("flex min-h-9 shrink-0 items-center gap-2 rounded-lg px-2.5 text-[14px] max-md:min-h-10 max-md:border max-md:border-line", a.key === pluginCategory ? "bg-accent-soft font-semibold text-accent" : "text-fg-2 hover:bg-surface hover:text-fg")}
                    >
                      <Puzzle size={15} aria-hidden="true" className="max-md:hidden" />
                      <span className="flex-1 whitespace-nowrap">{a.spec.label}</span>
                      <span className="font-mono text-[12px] text-subtle">{itemsOf(a.category).length}</span>
                    </Link>
                  ))}
                </>
              )}
              <Link
                to="/marketplace/$category"
                params={{ category: c }}
                search={q ? { q } : {}}
                aria-current={c === category && !own ? "page" : undefined}
                className={clsx("flex min-h-9 shrink-0 items-center gap-2 rounded-lg px-2.5 text-[14px] max-md:min-h-10 max-md:border max-md:border-line", c === "installed" && "md:mt-3", c === category && !own ? "bg-accent-soft font-semibold text-accent" : "text-fg-2 hover:bg-surface hover:text-fg")}
              >
                <Icon size={15} aria-hidden="true" className="max-md:hidden" />
                <span className="flex-1 whitespace-nowrap">{label}</span>
                <span className="font-mono text-[12px] text-subtle">{count(c)}</span>
              </Link>
              </Fragment>
            );
          })}
        </nav>

        <div className="flex min-w-0 flex-1 flex-col gap-4">
          {back && (
            <a href={back} className="flex items-center gap-1.5 text-[13.5px] text-accent hover:underline">
              <ArrowLeft size={14} aria-hidden="true" />
              Back to {backLabel ?? "where you were"}
            </a>
          )}
          <div className="flex flex-wrap items-end gap-3">
            <div className="flex min-w-60 flex-1 flex-col gap-1">
              <h1 className="text-[22px] font-semibold">{info.label}</h1>
              <p className="text-[13.5px] text-muted">{info.about}</p>
            </div>
            {sources.length > 1 && (
              <Select aria-label="From" value={from ?? ""} onChange={(e) => void navigate({ to: "/marketplace/$category", params: { category: own?.key ?? category }, search: (s) => ({ ...s, from: e.target.value || undefined }), replace: true })} className="max-sm:w-full">
                <option value="">All catalogs</option>
                {sources.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </Select>
            )}
            <label className="flex h-9 min-w-56 items-center gap-2 rounded-md border border-line bg-surface px-3 text-subtle focus-within:border-accent max-sm:w-full">
              <Search size={15} aria-hidden="true" />
              <input
                type="search"
                aria-label="Search the marketplace"
                placeholder="Search"
                value={q}
                onChange={(e) => void navigate({ to: "/marketplace/$category", params: { category: own?.key ?? category }, search: (s) => ({ ...s, q: e.target.value || undefined }), replace: true })}
                className="min-w-0 flex-1 bg-transparent text-fg outline-none"
              />
            </label>
          </div>

          <ErrorText error={market.error} />
          {own ? (
            ownItems.length > 0 ? (
              <ul aria-label={own.spec.label} className="grid gap-3 lg:grid-cols-2">
                {ownItems.map((offer) => (
                  <ItemCard key={`${offer.catalog}/${offer.entry.id}`} offer={offer} plugin={own.plugin.name} project={own.spec.project} />
                ))}
              </ul>
            ) : (
              market.data && <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">{query ? `Nothing here matches “${q}”.` : "The catalogs offer none yet."}</p>
            )
          ) : libraryCategories.includes(category) ? (
            <>
            <YourLibrary kind={libraryKind} query={query} />
            {team && <TeamLibrarySection kind={libraryKind} query={query} />}
            <h2 className="text-[15px] font-semibold">From the catalogs</h2>
            {library.length > 0 ? (
              <ul aria-label={info.label} className="grid gap-3 lg:grid-cols-2">
                {library.map((offer) => (
                  <LibraryCard key={`${offer.catalog}/${offer.entry.id}`} offer={offer} items={items} manage={manage} />
                ))}
              </ul>
            ) : (
              market.data && <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">{query ? `Nothing here matches “${q}”.` : "The catalogs offer none yet."}</p>
            )}
            </>
          ) : category === "updates" ? (
            <Updates items={updates} manage={manage} />
          ) : category === "develop" ? (
            <Collections query={query} />
          ) : shown.length > 0 ? (
            <ul aria-label={info.label} className="grid gap-3 lg:grid-cols-2">
              {shown.map((item) => (
                <PluginCard key={item.key} item={item} manage={manage} />
              ))}
            </ul>
          ) : (
            market.data && <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">{query ? `Nothing here matches “${q}”.` : category === "installed" ? "Nothing is installed." : "The catalogs offer nothing of this kind yet."}</p>
          )}

          {manage && (category === "updates" || category === "installed") && (
            <div className="flex flex-wrap items-center gap-3 text-[13px] text-subtle">
              <Button disabled={refresh.isPending} onClick={() => refresh.mutate()}>
                <RefreshCw size={14} aria-hidden="true" />
                {refresh.isPending ? "Checking…" : "Check for updates"}
              </Button>
              <span>{(market.data?.catalogs ?? []).map((c) => (c.problem ? `${c.name}: ${c.problem}` : `${c.name}: ${c.entries} ${c.entries === 1 ? "entry" : "entries"}`)).join(" · ")}</span>
              <ErrorText error={refresh.error} />
            </div>
          )}
          {manage && category !== "updates" && category !== "develop" && !libraryCategories.includes(category) && !own && <FromFile />}
          {!manage && <p className="text-[13px] text-subtle">The admins install what the marketplace offers, for everyone: ask one of them. A plugin from a plugin collection you are in you add yourself, for the people it is for.</p>}
          <p className="flex flex-wrap items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted">
            <Sparkles size={16} aria-hidden="true" className="text-accent" />
            <span className="min-w-52 flex-1">Not here? In a project, ask the assistant: it searches the marketplace, or has an agent build what you describe.</span>
          </p>
        </div>
      </div>
    </div>
    </AllowHost>
  );
}

/** "✓ Official · Stithy", "From a file". */
function Source({ item }: { item: Item }) {
  if (!item.catalog) return <span className="text-[12px] text-subtle">From a file</span>;

  return (
    <span className="flex items-center gap-1 text-[12px] text-subtle">
      {item.catalog === "stithy" && <Check size={12} aria-hidden="true" className="text-working" />}
      {item.catalog === "stithy" ? "Official" : "Catalog"} · {item.catalogName ?? item.catalog}
    </span>
  );
}

function PluginCard({ item, manage }: { item: Item; manage: boolean }) {
  const { manifest, installed, offer } = item;
  const Icon = categoryInfo[categoryOf(manifest)].icon;
  const adds = addsOf(manifest);

  return (
    <li className="flex flex-col gap-2.5 rounded-xl border border-line bg-panel p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-surface-2 text-accent">
          <Icon size={17} aria-hidden="true" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <Link to="/marketplace/plugin/$catalog/$pluginId" params={{ catalog: item.catalog ?? "file", pluginId: manifest.id }} className="text-[15px] font-semibold hover:text-accent">
            {manifest.name}
          </Link>
          <Source item={item} />
        </span>
      </div>
      {manifest.description && <p className="text-[13.5px] text-fg-2">{manifest.description}</p>}
      {installed && manage && <Problem plugin={installed} />}
      {adds.length > 0 && (
        <span className="flex flex-wrap gap-1.5">
          {adds.map((a) => (
            <span key={a.title} className="rounded-md bg-surface-2 px-2 py-0.5 text-[11.5px] text-fg-2">
              {a.title}
            </span>
          ))}
        </span>
      )}
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-1">
        <span className="flex-1 font-mono text-[12px] text-subtle">{installed?.manifest.version ?? manifest.version}</span>
        {installed ? (
          <>
            {offer?.update && !offer.update.skipped && <span className="text-[12.5px] text-waiting">{offer.update.version} {offer.update.waits ? "waits" : "comes"}</span>}
            {installed.state === "needs_grant" ? (
              manage && <AllowButton plugin={installed} />
            ) : (
              <span className={clsx("flex items-center gap-1 text-[12.5px]", installed.state === "running" ? "text-working" : "text-subtle")}>
                {installed.state === "running" && <Check size={13} aria-hidden="true" />}
                {installed.state === "running" ? "Installed" : installed.state === "stopped" ? "Stopped" : "Off"}
              </span>
            )}
            <Link to="/marketplace/plugin/$catalog/$pluginId" params={{ catalog: item.catalog ?? "file", pluginId: manifest.id }} aria-label={`Open ${manifest.name}`} className="rounded-md border border-line-strong px-3 py-1.5 text-[13px] text-fg-2 hover:bg-surface-2">
              Open
            </Link>
          </>
        ) : isInstalled(item) ? (
          <span className="flex items-center gap-1 text-[12.5px] text-working">
            <Check size={13} aria-hidden="true" />
            Installed
          </span>
        ) : offer?.for_people ? (
          <>
            <ForPeople offer={offer} name={manifest.name} />
            {manage && !offer.added && <InstallButton offer={offer} name={manifest.name} kept={offer.kept} label="Install for everyone" />}
          </>
        ) : (
          offer && manage && <InstallButton offer={offer} name={manifest.name} kept={offer.kept} />
        )}
      </div>
    </li>
  );
}

/** A plugin collection's plugin: added once for the collection's people, then each turns it on for themselves. */
function ForPeople({ offer, name }: { offer: Offer; name: string }) {
  const add = useAddForPeople();
  // Who the collection is for: "T19b ops", "Everyone", "Only you".
  const scope = useQuery(collectionsQuery).data?.find((c) => offer.catalog === `${COLLECTION_CATALOG}${c.id}`)?.scope_name;
  const people = scope === "Only you" ? "yourself" : scope === "Everyone" ? "everyone" : scope ?? "its people";

  if (offer.on_for_me) {
    return (
      <Link to="/settings/plugins" className="flex items-center gap-1 text-[12.5px] text-working hover:underline" title={`What ${name} may do for you: Settings → Plugins`}>
        <Check size={13} aria-hidden="true" />
        On for you
      </Link>
    );
  }

  if (offer.added) {
    return (
      <>
        {add.isSuccess && (
          <span role="status" className="text-[12.5px] text-subtle">
            Added for {people}: each turns it on for themselves.
          </span>
        )}
        <Link to="/settings/plugins" className="rounded-md border border-line-strong px-3 py-1.5 text-[13px] text-fg-2 hover:bg-surface-2" title={`${name} is added for ${people}: turn it on for yourself in Settings → Plugins, with what you allow it`}>
          Turn on for me
        </Link>
      </>
    );
  }

  return (
    <>
      <ErrorText error={add.error} />
      <Button variant="primary" onClick={() => add.mutate({ catalog: offer.catalog, id: offer.entry.id })} disabled={add.isPending} title={`Offers it to ${people}; each turns it on for themselves, with what they allow it (nothing runs before)`}>
        {add.isPending ? "Adding…" : `Add for ${people}`}
      </Button>
    </>
  );
}

/** A plugin collection's catalog's id, before the collection's (COLLECTION_CATALOG in crates/stithyd/src/services/catalogs.rs). */
const COLLECTION_CATALOG = "collection-";

/** What keeps an installed plugin from doing its part, on its card. */
function Problem({ plugin }: { plugin: PluginInfo }) {
  const problem = usePluginProblem(plugin);

  return problem && <p className={clsx("text-[12.5px]", plugin.state === "stopped" ? "text-[#ffb3ab]" : "text-waiting")}>{problem}</p>;
}

/** Installs from a catalog; what it asks is allowed in the dialog that follows (nothing runs before). */
function InstallButton({ offer, name, version, kept, label }: { offer: Offer; name: string; version?: string; kept?: boolean; label?: string }) {
  const install = useInstallFromCatalog();
  const allow = useContext(AllowContext);
  const manifest = newestManifest(offer);

  const click = () => {
    // New here: what it may do is asked first, and it is installed when allowed (Cancel leaves nothing behind).
    if (!version && manifest) allow(offered(offer, manifest), () => install.mutateAsync({ catalog: offer.catalog, id: offer.entry.id, allow: false }));
    else install.mutate({ catalog: offer.catalog, id: offer.entry.id, version, allow: false }, { onSuccess: (info) => info.state === "needs_grant" && allow(info) });
  };

  return (
    <>
      <Button variant="primary" disabled={install.isPending} aria-label={label ?? `Install ${name}`} onClick={click}>
        {install.isPending ? "Installing…" : (label ?? "Install")}
      </Button>
      {kept && !label && <span className="w-full text-right text-[12px] text-subtle">Its data from before is kept.</span>}
      <ErrorText error={install.error} onDismiss={() => install.reset()} />
    </>
  );
}

/** Installed, it waits for what it may do. */
function AllowButton({ plugin }: { plugin: PluginInfo }) {
  const allow = useContext(AllowContext);

  return (
    <Button variant="primary" aria-label={`Allow ${plugin.manifest.name}`} onClick={() => allow(plugin)}>
      Allow…
    </Button>
  );
}

/** A workflow or block of a catalog: what it needs, and adding it to the library (the plugins it needs with it, after one confirm). */
function LibraryCard({ offer, items, manage }: { offer: Offer; items: Item[]; manage: boolean }) {
  const add = useAddToLibrary();
  // Until it's known whether the viewer manages plugins, not "a plugin manager installs" to one who does.
  const access = useQuery(pluginAccessQuery);
  const library = useQuery(ownLibraryQuery);
  const [confirming, setConfirming] = useState(false);
  const newest = [...offer.entry.versions].sort((a, b) => compareVersions(b.version, a.version))[0];
  const plugins = [...new Set((newest?.needs ?? []).map((k) => k.split("/")[0] ?? k))];
  const needed = plugins.map((id) => ({ id, item: items.find((i) => i.manifest.id === id) }));
  const missing = needed.filter((n) => !isInstalled(n.item));
  const kind = offer.entry.kind === "workflow" ? "workflow" : "block";
  const had = library.data?.some((e) => !e.shared && e.kind === kind && e.name === offer.entry.name) ?? false;
  const Icon = kind === "workflow" ? Workflow : Blocks;

  const run = () => add.mutate({ catalog: offer.catalog, kind: offer.entry.kind, id: offer.entry.id, install_plugins: missing.length > 0, replace: false }, { onSuccess: () => setConfirming(false) });

  return (
    <li className="flex flex-col gap-2.5 rounded-xl border border-line bg-panel p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-surface-2 text-accent">
          <Icon size={17} aria-hidden="true" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <b className="text-[15px] font-semibold">{offer.entry.name}</b>
          <span className="flex items-center gap-1 text-[12px] text-subtle">
            {offer.catalog === "stithy" && <Check size={12} aria-hidden="true" className="text-working" />}
            {offer.catalog === "stithy" ? "Official" : "Catalog"} · {offer.catalog === "stithy" ? "Stithy" : offer.catalog}
          </span>
        </span>
      </div>
      {offer.entry.description && <p className="text-[13.5px] text-fg-2">{offer.entry.description}</p>}
      <span className="flex flex-wrap gap-1.5 text-[11.5px]">
        {needed.length === 0 && <span className="rounded-md bg-surface-2 px-2 py-0.5 text-fg-2">Stithy&apos;s own steps only</span>}
        {needed.map((n) => (
          <span key={n.id} className={clsx("rounded-md px-2 py-0.5", isInstalled(n.item) ? "bg-surface-2 text-fg-2" : "bg-waiting/15 text-waiting")}>
            Needs {n.item?.manifest.name ?? n.id}
            {isInstalled(n.item) ? "" : " (not installed)"}
          </span>
        ))}
      </span>
      <div className="mt-auto flex flex-wrap items-center justify-end gap-2 pt-1">
        {had || add.isSuccess ? (
          <span className="flex items-center gap-1 text-[12.5px] text-working">
            <Check size={13} aria-hidden="true" />
            In your library
          </span>
        ) : missing.length > 0 && !access.data ? null : missing.length > 0 && !manage ? (
          <span className="text-[12.5px] text-subtle">Needs plugins a plugin manager installs</span>
        ) : (
          <Button variant="primary" disabled={add.isPending} aria-label={`Add ${offer.entry.name} to my library`} onClick={() => (missing.length > 0 ? setConfirming(true) : run())}>
            Add to my library
          </Button>
        )}
      </div>
      <ErrorText error={add.error} onDismiss={() => add.reset()} />
      <Dialog open={confirming} onClose={() => setConfirming(false)} title={`Add ${offer.entry.name}?`}>
        <div className="flex flex-col gap-3 text-[13.5px]">
          <p className="text-fg-2">
            It uses steps of {missing.length === 1 ? "a plugin" : `${missing.length} plugins`} not installed here. They are installed for everyone, allowed what they ask:
          </p>
          <ul aria-label="Plugins it needs" className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line">
            {missing.map((n) => (
              <li key={n.id} className="flex flex-col gap-0.5 px-3 py-2.5">
                <b className="font-semibold">{n.item?.manifest.name ?? n.id}</b>
                <span className="text-[12.5px] text-subtle">{n.item ? permissionWords(n.item.manifest.permissions) : "no catalog offers it"}</span>
              </li>
            ))}
          </ul>
          <ErrorText error={add.error} />
          <DialogFooter>
            <Button onClick={() => setConfirming(false)}>Cancel</Button>
            <Button variant="primary" disabled={add.isPending || missing.some((n) => !n.item)} onClick={run}>
              Add and install {missing.length === 1 ? "1 plugin" : `${missing.length} plugins`}
            </Button>
          </DialogFooter>
        </div>
      </Dialog>
    </li>
  );
}

/** An item of a category a plugin adds (an automation): added to the project picked, then opened there. */
function ItemCard({ offer, plugin, project }: { offer: Offer; plugin: string; project: boolean }) {
  const add = useAddToLibrary();
  const projects = useQuery({ ...projectsQuery, enabled: project });
  const [picking, setPicking] = useState(false);
  const [into, setInto] = useState("");
  const list = projects.data ?? [];
  const target = into || list[0]?.id || "";

  const run = () => {
    const req: AddRequest = { catalog: offer.catalog, kind: "item", id: offer.entry.id, install_plugins: false, replace: false };

    if (project) req.project = target;
    add.mutate(req, { onSuccess: () => setPicking(false) });
  };

  return (
    <li className="flex flex-col gap-2.5 rounded-xl border border-line bg-panel p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-surface-2 text-accent">
          <Puzzle size={17} aria-hidden="true" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <b className="text-[15px] font-semibold">{offer.entry.name}</b>
          <span className="text-[12px] text-subtle">
            For {plugin} · {offer.catalog === "stithy" ? "Stithy" : offer.catalog}
          </span>
        </span>
      </div>
      {offer.entry.description && <p className="text-[13.5px] text-fg-2">{offer.entry.description}</p>}
      <div className="mt-auto flex flex-wrap items-center justify-end gap-2 pt-1">
        {add.data?.link ? (
          <a href={add.data.link} className="flex items-center gap-1 text-[13px] text-accent hover:underline">
            <Check size={13} aria-hidden="true" />
            Added: open it
          </a>
        ) : (
          <Button variant="primary" disabled={add.isPending} aria-label={`Add ${offer.entry.name}`} onClick={() => (project ? setPicking(true) : run())}>
            {project ? "Add to a project" : "Add"}
          </Button>
        )}
      </div>
      <ErrorText error={add.error} onDismiss={() => add.reset()} />
      <Dialog open={picking} onClose={() => setPicking(false)} title={`Add ${offer.entry.name}`}>
        <div className="flex flex-col gap-3 text-[13.5px]">
          <p className="text-fg-2">It is added paused: look at it there, then turn it on.</p>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] text-muted">Project</span>
            <Select aria-label="Project" value={target} onChange={(e) => setInto(e.target.value)}>
              {list.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </Select>
          </label>
          {projects.isSuccess && list.length === 0 && <p className="text-subtle">You have no project yet.</p>}
          <ErrorText error={add.error} />
          <DialogFooter>
            <Button onClick={() => setPicking(false)}>Cancel</Button>
            <Button variant="primary" disabled={add.isPending || !target} onClick={run}>
              Add
            </Button>
          </DialogFooter>
        </div>
      </Dialog>
    </li>
  );
}

/** Updates waiting for an admin: why, Update, Not now. */
function Updates({ items, manage }: { items: Item[]; manage: boolean }) {
  const skip = useSkipUpdate();

  if (items.length === 0) return <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">Everything is up to date.</p>;

  return (
    <ul aria-label="Updates" className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-panel">
      {items.map(({ key, manifest, installed, offer }) => {
        const update = offer?.update;

        if (!update || !offer || !installed) return null;

        return (
          <li key={key} className="flex flex-wrap items-center gap-3 px-4 py-3">
            <span className="flex min-w-60 flex-1 flex-col gap-0.5">
              <Link to="/marketplace/plugin/$catalog/$pluginId" params={{ catalog: offer.catalog, pluginId: manifest.id }} className="font-semibold hover:text-accent">
                {manifest.name}
              </Link>
              <span className="font-mono text-[12px] text-subtle">
                {installed.manifest.version} → {update.version}
              </span>
              <span className="text-[13px] text-fg-2">{update.waits ? waitsWords(update) : "Installs by itself at the next check."}</span>
              {update.notes && <span className="text-[12.5px] text-subtle">{update.notes}</span>}
            </span>
            {manage && (
              <span className="flex gap-2">
                <Button onClick={() => skip.mutate({ id: manifest.id, version: update.version })}>Not now</Button>
                <InstallButton offer={offer} name={manifest.name} version={update.version} label={`Update to ${update.version}`} />
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** A .stithy package someone gave you, or your agents built. */
function FromFile() {
  const install = useInstallPlugin();
  const file = useRef<HTMLInputElement>(null);
  const navigate = useNavigate();
  const [dragging, setDragging] = useState(false);
  const installed = (info: PluginInfo) => void navigate({ ...pluginPage(info), search: info.state === "needs_grant" ? { allow: true } : {} });

  const upload = (f: File | undefined) => {
    if (f) install.mutate(f, { onSuccess: installed });
  };

  const drop = (e: DragEvent) => {
    e.preventDefault();
    setDragging(false);
    upload(e.dataTransfer.files[0]);
  };

  return (
    <section
      aria-labelledby="market-file"
      className="flex flex-col gap-2"
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={drop}
    >
      <h2 id="market-file" className="font-mono text-[12px] tracking-[0.1em] text-subtle uppercase">
        From a file
      </h2>
      <div className={clsx("flex flex-wrap items-center gap-3 rounded-xl border border-dashed px-4 py-3", dragging ? "border-accent" : "border-line-strong")}>
        <span className="min-w-52 flex-1 text-[13.5px] text-muted">A .stithy package someone gave you, or your agents built. Drop it here; a newer version of one you have updates it.</span>
        <Button disabled={install.isPending} onClick={() => file.current?.click()}>
          <Upload size={15} aria-hidden="true" />
          {install.isPending ? "Adding…" : "Choose a .stithy file"}
        </Button>
        <input
          ref={file}
          type="file"
          accept=".stithy"
          aria-label="Plugin package"
          className="hidden"
          onChange={(e) => {
            upload(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
      </div>
      <ErrorText error={install.error} onDismiss={() => install.reset()} />
    </section>
  );
}

/** A heading of the plugin's page. */
function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = `market-${title.toLowerCase().replaceAll(/[^a-z]+/g, "-")}`;

  return (
    <section aria-labelledby={id} className="flex flex-col gap-2.5 rounded-xl border border-line bg-panel px-4 py-4">
      <h2 id={id} className="font-mono text-[11.5px] tracking-[0.1em] text-subtle uppercase">
        {title}
      </h2>
      {children}
    </section>
  );
}

/** A plugin of a catalog: what it brings and may do, where it's used, its versions. */
export function MarketplacePluginPage({ catalog, pluginId, allow }: { catalog: string; pluginId: string; allow: boolean }) {
  const { market, manage, items, plugins } = useItems();
  // Under the catalog asked for; an installed one also when its catalog no longer offers it.
  const item = items.find((i) => (i.catalog ?? "file") === catalog && i.manifest.id === pluginId) ?? items.find((i) => i.installed && i.manifest.id === pluginId);
  const navigate = useNavigate();

  if (!item) {
    return (
      <div className="flex min-h-full flex-col">
        <PageHeader title="Marketplace" leading={<BackButton up={() => void navigate({ to: "/marketplace/$category", params: { category: "all" } })} />} />
        <div className="mx-auto w-full max-w-3xl p-4 sm:p-6">
          <ErrorText error={market.error ?? plugins.error} />
          {market.data && (plugins.data || !manage) && <p className="text-subtle">Nothing installed or offered is “{pluginId}”.</p>}
        </div>
      </div>
    );
  }

  const { manifest, installed, offer } = item;
  const update = offer?.update;
  const category = categoryOf(manifest);
  const versions = [...(offer?.entry.versions ?? [])].sort((a, b) => compareVersions(b.version, a.version));
  const managed = installed && manage;

  return (
    <AllowHost>
    <div className="flex min-h-full flex-col">
      <PageHeader title={manifest.name} leading={<BackButton up={() => void navigate({ to: "/marketplace/$category", params: { category: isInstalled(item) ? "installed" : category } })} />} />
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-4 p-4 sm:p-6">
        <Link to="/marketplace/$category" params={{ category: isInstalled(item) ? "installed" : category }} className="flex items-center gap-1.5 text-[13.5px] text-accent hover:underline">
          <ArrowLeft size={14} aria-hidden="true" />
          {categoryInfo[isInstalled(item) ? "installed" : category].label}
        </Link>
        <div className="flex flex-wrap items-start gap-4">
          <div className="flex min-w-64 flex-1 flex-col gap-1.5">
            <h1 className="text-[24px] font-semibold">{manifest.name}</h1>
            <span className="flex flex-wrap items-center gap-1 text-[12.5px] text-subtle">
              <Source item={item} />
              {manifest.author && <span>· by {manifest.author}</span>}
              {offer?.entry.default && <span>· part of the default set</span>}
            </span>
            {manifest.description && <p className="text-[14px] text-fg-2">{manifest.description}</p>}
          </div>
          <div className="flex flex-col items-end gap-2">
            {installed ? (
              <span className="flex items-center gap-1 text-[13px] text-working">
                <Check size={14} aria-hidden="true" />
                Installed <span className="font-mono">{installed.manifest.version}</span>
              </span>
            ) : isInstalled(item) ? (
              <span className="flex items-center gap-1 text-[13px] text-working">
                <Check size={14} aria-hidden="true" />
                Installed <span className="font-mono">{offer?.installed}</span>
              </span>
            ) : offer?.for_people ? (
              <>
                <ForPeople offer={offer} name={manifest.name} />
                {manage && !offer.added && <InstallButton offer={offer} name={manifest.name} kept={offer.kept} label="Install for everyone" />}
              </>
            ) : (
              offer && manage && <InstallButton offer={offer} name={manifest.name} kept={offer.kept} />
            )}
          </div>
        </div>

        {installed && offer && update && !update.skipped && (
          <div role="status" className="flex flex-wrap items-center gap-3 rounded-xl border border-waiting/40 bg-waiting/10 px-4 py-3 text-[13.5px]">
            <span className="min-w-60 flex-1">
              <b>{update.version}</b> {update.waits ? `waits for you. ${waitsWords(update)}` : "installs by itself at the next check."} {update.notes}
            </span>
            {manage && <InstallButton offer={offer} name={manifest.name} version={update.version} label={`Update to ${update.version}`} />}
          </div>
        )}

        {managed ? (
          <InstalledPlugin
            key={installed.manifest.id}
            plugin={installed}
            allow={allow}
            onAllowClosed={() => allow && void navigate({ to: ".", search: {}, replace: true })}
            onRemoved={() => void navigate({ to: "/marketplace/$category", params: { category: "installed" } })}
          />
        ) : (
          <div className="grid gap-4 md:grid-cols-2">
            <Section title="What it brings">
              {addsOf(manifest).map((a) => (
                <p key={a.title} className="flex flex-col text-[13.5px]">
                  <b className="font-medium">{a.title}</b>
                  <span className="text-[12.5px] text-subtle">{a.detail}</span>
                </p>
              ))}
            </Section>
            <Section title="What it may do">
              {mayGroups(manifest.permissions, !!manifest.harness).map(([title, text]) => (
                <p key={title} className="flex flex-col text-[13.5px]">
                  <b className="font-medium">{title}</b>
                  <span className="text-[12.5px] text-subtle">{text}</span>
                </p>
              ))}
              {mayGroups(manifest.permissions, !!manifest.harness).length === 0 && <p className="text-[13.5px] text-subtle">Nothing outside itself.</p>}
            </Section>
          </div>
        )}

        {(managed || versions.length > 0) && (
          <div className="grid gap-4 md:grid-cols-2">
            {managed && <WhereUsed plugin={installed} />}
            {versions.length > 0 && (
              <Section title="Versions">
                <ul className="flex flex-col gap-2 text-[13.5px]">
                  {versions.map((v) => {
                    const current = installed?.manifest.version === v.version;
                    const kept = installed?.previous === v.version;

                    return (
                      <li key={v.version} className="flex flex-wrap items-center gap-2">
                        <span className="w-16 font-mono text-[12.5px]">{v.version}</span>
                        <span className="flex-1 text-[12.5px] text-subtle">{current ? "Installed" : kept ? "Kept: the version before the last update" : update?.version === v.version ? (update.waits ? "Waits for you" : "Newer") : (v.notes ?? "")}</span>
                        {kept && manage && <GoBack plugin={installed} version={v.version} />}
                      </li>
                    );
                  })}
                </ul>
              </Section>
            )}
          </div>
        )}
      </div>
    </div>
    </AllowHost>
  );
}

function GoBack({ plugin, version }: { plugin: PluginInfo; version: string }) {
  const back = useGoBack();

  return (
    <>
      <Button disabled={back.isPending} onClick={() => back.mutate(plugin.manifest.id)}>
        Go back to {version}
      </Button>
      <ErrorText error={back.error} onDismiss={() => back.reset()} />
    </>
  );
}

/** Where its parts are used: what removing it would break. */
function WhereUsed({ plugin }: { plugin: PluginInfo }) {
  const report = useQuery(pluginRemovalQuery(plugin.manifest.id));
  const uses = (report.data?.parts ?? []).flatMap((p) => p.uses.map((u) => ({ ...u, part: p.name })));

  return (
    <Section title="Where it's used">
      {uses.length === 0 && report.data && <p className="text-[13.5px] text-subtle">Nothing depends on it yet.</p>}
      {uses.map((u) => (
        <p key={`${u.part}/${u.label}`} className="flex flex-col text-[13.5px]">
          {u.link ? (
            <a href={u.link} className="text-accent hover:underline">
              {u.label}
            </a>
          ) : (
            u.label
          )}
          <span className="text-[12.5px] text-subtle">{u.part}</span>
        </p>
      ))}
    </Section>
  );
}
