import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { BookOpen, Check, Search, X } from "lucide-react";

import { labels } from "../../sensitivity";
import { Button, ErrorText, Input, Select } from "../../components/ui";
import { frame, useBar } from "../frame";
import { DiffLines, KnowledgeCard, KnowledgeDialog } from "./Knowledge";
import { branchCheckQuery, knowledgeQuery, seenQuery, useReviewKnowledge, type KnowledgeFilter } from "./queries";
import type { SourceKind } from "./types";

// The project's knowledge: what its tasks learned, as short facts with their
// sources. Agents' proposals wait under "To review"; people add their own.

type Show = "review" | "stale" | "disputed" | "accepted" | "all";

const states: Record<Show, string | undefined> = {
  review: "proposed",
  stale: "accepted",
  disputed: "accepted,proposed",
  accepted: "accepted",
  all: undefined,
};

const emptyText: Record<Show, string> = {
  review: "Nothing to review",
  stale: "Nothing out of date",
  disputed: "Nothing disputed",
  accepted: "No knowledge yet",
  all: "No knowledge yet",
};

/** What the page shows, kept in the page's address (Stithy's `at`), so a view can be linked and survives a reload. */
interface Search {
  show?: Show;
  q?: string;
  category?: string;
  tag?: string;
  topic?: string;
  label?: string;
  /** One entry asked for: "K8". */
  entry?: string;
  /** Another plugin's filter (`<plugin>/<id>`): its entries, in any state. */
  only?: string;
}

const shows: readonly Show[] = ["review", "stale", "disputed", "accepted", "all"];

/** `show=review&q=…`, or "K8" alone (a link to an entry). */
function searchOf(at: string | null): Search {
  if (!at) return {};

  if (/^K\d+$/i.test(at)) return { entry: at };

  const p = new URLSearchParams(at);
  const get = (key: string) => p.get(key) || undefined;
  const show = shows.find((s) => s === p.get("show"));

  return { show, q: get("q"), category: get("category"), tag: get("tag"), topic: get("topic"), label: get("label"), entry: get("entry"), only: get("only") };
}

function atOf(search: Search): string | null {
  const p = new URLSearchParams(Object.entries(search).filter((e): e is [string, string] => !!e[1]));
  const at = p.toString();

  return at || null;
}

export function KnowledgePage({ projectId }: { projectId: string }) {
  const [search, setSearchState] = useState<Search>(() => searchOf(frame().at));

  const setSearch = (patch: Partial<Search>) => {
    const next = { ...search, ...patch, entry: undefined };

    setSearchState(next);
    void frame().setAt(atOf(next));
  };

  const { q: text = "", category = "", tag = "", topic = "", label = "" } = search;
  const entryNumber = Number(/^K?(\d+)$/i.exec(search.entry ?? "")?.[1] ?? Number.NaN);
  const [opened, setOpened] = useState<Show | null>(null);
  const chosen = search.entry ? "all" : (search.show ?? opened);

  const setChosen = (show: Show) => {
    setOpened(show);
    setSearch({ show, only: undefined });
  };

  const only = search.entry ? undefined : search.only;

  const setTag = (t: string) => setSearch({ tag: t || undefined });
  const setTopic = (t: string) => setSearch({ topic: t || undefined });
  const [adding, setAdding] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  // What waits for review, for its count and as the default view while there is any.
  const waiting = useQuery(knowledgeQuery(projectId, { state: "proposed" }));
  const show: Show = chosen ?? (waiting.data?.to_review ? "review" : "accepted");

  // Which it opened with stays, also once the last proposal is reviewed.
  useEffect(() => {
    if (chosen === null && waiting.data) setOpened(waiting.data.to_review ? "review" : "accepted");
  }, [chosen, waiting.data]);

  // One entry asked for (a link to K8): every entry, no filter, that one highlighted.
  const one = !Number.isNaN(entryNumber);

  const filter: KnowledgeFilter = one
    ? {}
    : {
        state: only ? undefined : states[show],
        only,
        q: text.trim() || undefined,
        category: category || undefined,
        tag: tag || undefined,
        stale: show === "stale" ? "true" : undefined,
        disputed: show === "disputed" ? "true" : undefined,
        topic: topic || undefined,
        label: label || undefined,
      };

  const list = useQuery(knowledgeQuery(projectId, filter));
  const review = useReviewKnowledge(projectId);
  const data = list.data ?? waiting.data;
  const settings = data?.settings;

  // Its buttons, in Stithy's bar above the page.
  useBar(
    [
      { id: "guidelines", label: "Guidelines", icon: "settings", title: "How it is written and handed to agents" },
      { id: "add", label: "Add", icon: "plus", primary: true, disabled: !settings },
    ],
    (id) => (id === "add" ? setAdding(true) : void frame().go(`/p/${projectId}/settings#knowledge`)),
  );
  const entries = list.data?.entries ?? [];
  const toReview = waiting.data?.to_review ?? 0;
  const outOfDate = waiting.data?.out_of_date ?? 0;
  const disputed = waiting.data?.disputed ?? 0;
  const topics = waiting.data?.topics ?? [];

  // Out of date only while something is (or it is the one shown).
  const stale: [Show, string][] = outOfDate > 0 || show === "stale" ? [["stale", `Out of date (${outOfDate})`]] : [];
  const contested: [Show, string][] = disputed > 0 || show === "disputed" ? [["disputed", `Disputed (${disputed})`]] : [];
  const tabs: [Show, string][] = [["review", toReview ? `To review (${toReview})` : "To review"], ...stale, ...contested, ["accepted", "Accepted"], ["all", "All"]];
  // Other plugins' filters ("Limited or shared"), while they let something through or are the one shown.
  const pluginTabs = (waiting.data?.filters ?? []).filter((f) => f.count > 0 || only === f.key);

  const filtered = !!(filter.q || filter.category || filter.tag || filter.topic || filter.label || filter.only);

  const missing = one && !!list.data && !list.data.entries.some((k) => k.number === entryNumber);

  // The linked entry, once listed: into view.
  useEffect(() => {
    if (!one || !list.data) return;
    document.getElementById(`k${entryNumber}`)?.scrollIntoView({ block: "center" });
  }, [one, entryNumber, list.data]);

  return (
    <div className="flex h-full flex-col">
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 p-4 sm:p-5">
        <p className="text-[13px] text-subtle">
          What the project's tasks learned, each with where it came from. Agents propose entries; their own task uses them at once, the others once {waiting.data?.can_review === false ? "the project's reviewers accept" : "you accept"} them. Agents start with
          the titles most likely to matter and read the rest when they need it.
        </p>
        <div role="tablist" aria-label="Show" className="flex flex-wrap gap-1">
          {tabs.map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="tab"
              aria-selected={!only && show === value}
              onClick={() => setChosen(value)}
              className={clsx("min-h-9 rounded-md px-3 text-[13.5px] max-sm:min-h-11", !only && show === value ? "bg-surface-2 font-medium text-fg" : "text-muted hover:text-fg")}
            >
              {label}
            </button>
          ))}
          {pluginTabs.map((f) => (
            <button
              key={f.key}
              type="button"
              role="tab"
              aria-selected={only === f.key}
              onClick={() => setSearch({ only: f.key })}
              className={clsx("min-h-9 rounded-md px-3 text-[13.5px] max-sm:min-h-11", only === f.key ? "bg-surface-2 font-medium text-fg" : "text-muted hover:text-fg")}
            >
              {f.name} ({f.count})
            </button>
          ))}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <label className="relative min-w-0 flex-1 basis-56">
            <Search size={15} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-subtle" aria-hidden="true" />
            <Input type="search" aria-label="Search knowledge" placeholder="Search, or K12" value={text} onChange={(e) => setSearch({ q: e.target.value || undefined })} className="w-full pl-8" />
          </label>
          <Select aria-label="Category" value={category} onChange={(e) => setSearch({ category: e.target.value || undefined })} className="!w-auto">
            <option value="">All categories</option>
            {settings?.categories.map((c) => (
              <option key={c} value={c}>
                {c}
              </option>
            ))}
          </Select>
          {topics.length > 0 && (
            <Select aria-label="Topic" value={topic} onChange={(e) => setTopic(e.target.value)} className="!w-auto">
              <option value="">All topics</option>
              {topics.map((t) => (
                <option key={t} value={t}>
                  {t}
                </option>
              ))}
            </Select>
          )}
          <Select aria-label="Label" value={label} onChange={(e) => setSearch({ label: labels.find((l) => l.label === e.target.value)?.label })} className="!w-auto">
            <option value="">All labels</option>
            {/* Below the organisation's floor no entry can be: not offered. */}
            {labels.slice(Math.max(0, labels.findIndex((l) => l.label === list.data?.min_label))).map((l) => (
              <option key={l.label} value={l.label}>
                {l.name}
              </option>
            ))}
          </Select>
          {tag && (
            <Button variant="ghost" onClick={() => setTag("")} title="Show every tag">
              #{tag} <X size={14} aria-hidden="true" />
            </Button>
          )}
        </div>
        <ErrorText error={list.error ?? review.error} />
        {missing && (
          <p role="status" className="rounded-lg border border-line bg-panel px-3 py-2 text-[12.5px] text-fg-2">
            There is no K{entryNumber} in this project, or it isn't yours to see.
          </p>
        )}
        {notice && (
          <div className="flex items-start gap-2 rounded-lg border border-line bg-panel py-1 pr-1 pl-3 text-[12.5px] text-fg-2">
            <p role="status" className="min-w-0 flex-1 py-1">
              {notice}
            </p>
            <Button variant="ghost" aria-label="Close" title="Close" onClick={() => setNotice(null)}>
              <X size={14} aria-hidden="true" />
            </Button>
          </div>
        )}
        {show === "review" && entries.length > 1 && !filtered && list.data?.can_review && (
          <div className="flex items-center justify-between gap-3 rounded-lg border border-line bg-panel px-3 py-2">
            <p className="text-[13px] text-fg-2">Read them first: once accepted, every task's agents rely on them.</p>
            <Button disabled={review.isPending} onClick={() => review.mutate({ ids: entries.map((k) => k.id), accept: true })}>
              <Check size={14} aria-hidden="true" /> Accept all {entries.length}
            </Button>
          </div>
        )}
        {list.data && entries.length === 0 && (
          <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-line px-4 py-8 text-center text-subtle">
            <BookOpen size={22} aria-hidden="true" />
            <p className="text-fg-2">{filtered ? "Nothing matches" : emptyText[show]}</p>
            {!filtered && (show === "accepted" || show === "all") && (
              <p className="max-w-md text-[13px]">Agents propose what they learn while they work, and your answers to their questions are kept here. You can add facts yourself too.</p>
            )}
          </div>
        )}
        {settings && (
          <ul aria-label="Knowledge" className="flex flex-col gap-3">
            {entries.map((k) => (
              <KnowledgeCard key={k.id} projectId={projectId} entry={k} settings={settings} canReview={list.data?.can_review} onTag={setTag} onTopic={setTopic} highlighted={one && k.number === entryNumber} onNotice={setNotice} />
            ))}
          </ul>
        )}
      </div>
      {adding && settings && <KnowledgeDialog projectId={projectId} settings={settings} topics={topics} onClose={() => setAdding(false)} />}
    </div>
  );
}

/** A task's knowledge: what was learned on it, proposals to review first. */
/** What a task learned, in its details: a line per entry, and what waits; nothing at all while there is nothing. All of it opens in Stithy's dialog. */
export function TaskKnowledgeSummary({ projectId, taskId }: { projectId: string; taskId: string }) {
  const client = useQueryClient();
  const list = useQuery(knowledgeQuery(projectId, { task: taskId }));
  const branch = useQuery(branchCheckQuery(projectId, taskId));
  const seen = useQuery(seenQuery(projectId, taskId));
  const entries = [...(list.data?.entries ?? [])].sort((a, b) => Number(b.state === "proposed") - Number(a.state === "proposed"));
  const changed = new Set(branch.data?.changes.map((c) => c.number) ?? []).size;
  const read = seen.data?.length ?? 0;

  if (list.error) return <ErrorText error={list.error} />;

  if (entries.length === 0 && changed === 0 && read === 0) return null;

  const open = async () => {
    await frame().dialog({ plugin: "knowledge", view: "learned", at: taskId, title: "Knowledge of this task" });
    void client.invalidateQueries({ queryKey: ["knowledge"] });
  };

  const shown = entries.slice(0, 5);
  // The frame is narrow on a desktop too: tall enough for a finger only where one points.
  const line = "flex min-h-7 w-full min-w-0 items-center gap-2 text-left text-[12.5px] hover:text-fg pointer-coarse:min-h-11";

  return (
    <ul aria-label="Learned on this task" className="flex flex-col">
      {shown.map((k) => (
        <li key={k.id}>
          <button type="button" onClick={() => void open()} className={clsx(line, "text-fg-2")}>
            <span className="shrink-0 font-mono text-[11.5px] text-subtle">K{k.number}</span>
            <span className="min-w-0 flex-1 truncate">{k.title}</span>
            {k.state === "proposed" && <span className="shrink-0 rounded bg-accent-soft px-1.5 text-[11px] text-[#ffb98a]">To review</span>}
          </button>
        </li>
      ))}
      {entries.length > shown.length && (
        <li>
          <button type="button" onClick={() => void open()} className={clsx(line, "text-accent")}>
            and {entries.length - shown.length} more
          </button>
        </li>
      )}
      {changed > 0 && (
        <li>
          <button type="button" onClick={() => void open()} className={clsx(line, "text-[#f5d59a]")}>
            ⚠ This branch changes code {changed === 1 ? "an entry cites" : `${changed} entries cite`}
          </button>
        </li>
      )}
      <li>
        <button type="button" onClick={() => void open()} className={clsx(line, "text-accent")}>
          {entries.length === 0 ? `What its agents read (${read})` : "All of it, and what its agents read"}
        </button>
      </li>
    </ul>
  );
}

export function TaskKnowledge({ projectId, taskId }: { projectId: string; taskId: string }) {
  const list = useQuery(knowledgeQuery(projectId, { task: taskId }));
  const [reading, setReading] = useState(false);
  const seen = useQuery({ ...seenQuery(projectId, taskId), enabled: reading });
  const branch = useQuery(branchCheckQuery(projectId, taskId));
  const [opened, setOpened] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const settings = list.data?.settings;
  const entries = [...(list.data?.entries ?? [])].sort((a, b) => Number(b.state === "proposed") - Number(a.state === "proposed"));

  return (
    // Padded as Stithy's dialogs are: the frame is the dialog's whole width.
    <div className="flex flex-col gap-3 p-4">
      <ErrorText error={list.error} />
      {notice && (
        <div className="flex items-start gap-2 rounded-lg border border-line bg-panel py-1 pr-1 pl-3 text-[12.5px] text-fg-2">
          <p role="status" className="min-w-0 flex-1 py-1">
            {notice}
          </p>
          <Button variant="ghost" aria-label="Close" title="Close" onClick={() => setNotice(null)}>
            <X size={14} aria-hidden="true" />
          </Button>
        </div>
      )}
      {list.data && entries.length === 0 && (
        <p className="text-[13px] text-subtle">
          Nothing learned on this task yet. Its agents propose what a later task should know, with where it came from; your answers to their questions are kept too. All of it is in the
          project's{" "}
          <button type="button" onClick={() => void frame().go(`/p/${projectId}/views/knowledge/entries`)} className="text-accent hover:underline">
            Knowledge
          </button>
          .
        </p>
      )}
      {settings && (
        <ul aria-label="Knowledge" className="flex flex-col gap-3">
          {entries.map((k) => (
            <KnowledgeCard key={k.id} projectId={projectId} entry={k} settings={settings} canReview={list.data?.can_review} onNotice={setNotice} />
          ))}
        </ul>
      )}
      {branch.data && branch.data.changes.length > 0 && (
        <section aria-label="Changed on this task's branch" className="flex flex-col gap-2 rounded-xl border border-[#f5d59a]/40 bg-surface px-3.5 py-2.5">
          <h3 className="text-[13px] font-medium text-fg-2">⚠ Changed on this task's branch</h3>
          <p className="text-[12px] text-subtle">
            This task changes code these entries cite (in its commits or not committed yet), compared with {branch.data.branch ? `where ${branch.data.branch} left` : "its base"}
            {branch.data.base && (
              <>
                {" "}
                at <span className="font-mono">{branch.data.base.slice(0, 8)}</span>
              </>
            )}
            . Once merged they will read as changed: edit them now, or confirm them then.
          </p>
          <ul className="flex flex-col gap-1.5 text-[12.5px]">
            {branch.data.changes.map((c) => {
              const key = `${c.number} ${c.reference}`;

              return (
                <li key={key} className="flex min-w-0 flex-col gap-1">
                  <div className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                    <button type="button" onClick={() => void frame().go(`/p/${projectId}/views/knowledge/entries?at=K${c.number}`)} className="text-left text-accent hover:underline">
                      K{c.number} {c.title}
                    </button>
                    <span className="font-mono text-[11.5px] text-subtle [overflow-wrap:anywhere]">{c.reference}</span>
                    {c.gone ? (
                      <span className="text-[11.5px] text-[#f5d59a]">the file is removed</span>
                    ) : (
                      <button type="button" aria-expanded={opened === key} onClick={() => setOpened(opened === key ? null : key)} className="min-h-9 text-[11.5px] text-accent hover:underline">
                        {opened === key ? "Hide the change" : "Show the change"}
                      </button>
                    )}
                  </div>
                  {opened === key && (
                    <div aria-label="What changed" className="max-h-72 overflow-auto rounded-md border border-line bg-panel py-1 font-mono text-[11.5px]">
                      <DiffLines lines={c.diff} />
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </section>
      )}
      <details className="rounded-xl border border-line bg-surface px-3.5 py-2.5" onToggle={(e) => setReading(e.currentTarget.open)}>
        <summary className="cursor-pointer text-[13px] text-fg-2">What its agents read</summary>
        <p className="mt-1 text-[12px] text-subtle">The pages and files its agents opened with their read and fetch tools, and the MCP tools they called: the sources they could cite. What a shell command printed isn't counted.</p>
        <ErrorText error={seen.error} />
        {seen.data?.length === 0 && <p className="mt-2 text-[12.5px] text-subtle">Nothing yet.</p>}
        {seen.data && seen.data.length > 0 && (
          <ul aria-label="What its agents read" className="mt-2 flex flex-col gap-1 text-[12.5px]">
            {seen.data.map((s) => (
              <li key={`${s.kind} ${s.reference} ${s.url ?? ""}`} className="flex min-w-0 items-baseline gap-2">
                <span className="w-16 shrink-0 text-[11px] text-subtle">{seenKind(s.kind)}</span>
                <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                  {s.url ? (
                    <a href={s.url} target="_blank" rel="noreferrer" className="text-accent hover:underline">
                      {s.kind === "mcp" ? `${s.reference}: ${s.url}` : s.reference}
                    </a>
                  ) : (
                    <span className="font-mono text-[12px]">{s.reference}</span>
                  )}
                </span>
                {s.times > 1 && <span className="shrink-0 text-[11px] text-subtle">{s.times}×</span>}
              </li>
            ))}
          </ul>
        )}
      </details>
    </div>
  );
}

const seenKind = (kind: SourceKind) => (kind === "url" ? "Page" : kind === "mcp" ? "MCP tool" : "File");
