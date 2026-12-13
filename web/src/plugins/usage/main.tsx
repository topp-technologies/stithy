// Usage's views, in its plugin's frame: a project's page (spend by day,
// column, task, label, person and model), a task's tab (by step and by
// agent) and its page across the person's projects. A plugin of views
// alone: everything comes from Stithy's API (`/projects/<p>/usage?by=…`).
// Built by vite.views.config.ts with STITHY_VIEWS_OF=usage.

import "../views.css";
import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider, useQueries, useQuery } from "@tanstack/react-query";

import { api, type Board, type TokenUsage } from "../../api";
import { ErrorText } from "../../components/ui";
import { boardQuery, peopleQuery, projectsQuery, sessionsQuery, taskUsageQuery } from "../../queries";
import { compactTokens, formatCost, isEmpty, tokens, usageDetail, usageLabel } from "../../usage";
import { placeName } from "../../workflowEdit";
import { connect, frame } from "../frame";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

/** What `/projects/<p>/usage?by=…` answers. */
interface Group {
  key: string | null;
  usage: TokenUsage;
}

type By = "day" | "place" | "task" | "person" | "model" | "workflow";

const DAY = 86_400;
const PERIODS = [7, 30, 90];

const zero = (): TokenUsage => ({ input: 0, output: 0, cache_read: 0, cache_write: 0, cost_usd: 0, unpriced_tokens: 0 });

function add(a: TokenUsage, b: TokenUsage): TokenUsage {
  return {
    input: a.input + b.input,
    output: a.output + b.output,
    cache_read: a.cache_read + b.cache_read,
    cache_write: a.cache_write + b.cache_write,
    cost_usd: a.cost_usd + b.cost_usd,
    unpriced_tokens: a.unpriced_tokens + b.unpriced_tokens,
  };
}

const sum = (groups: Group[]) => groups.reduce((t, g) => add(t, g.usage), zero());

/** What a row is ranked by: its cost, else its tokens. */
const weight = (u: TokenUsage) => (u.cost_usd > 0 ? u.cost_usd : tokens(u) / 1e9);

const usageOf = (project: string, by: By, since: number, workflow?: string) =>
  ({
    queryKey: ["usage", project, by, since, workflow ?? null],
    queryFn: () => api<Group[]>(`/projects/${project}/usage?by=${by}&since=${since}${workflow ? `&workflow=${workflow}` : ""}`),
  }) as const;

/** The start of today (UTC, as the API's days), `days` back. */
const sinceOf = (days: number) => (Math.floor(Date.now() / 1000 / DAY) - days + 1) * DAY;

function Period({ days, onDays }: { days: number; onDays: (d: number) => void }) {
  return (
    <div role="tablist" aria-label="Period" className="flex gap-1">
      {PERIODS.map((d) => (
        <button
          key={d}
          type="button"
          role="tab"
          aria-selected={d === days}
          onClick={() => onDays(d)}
          className="rounded-md px-2.5 py-1.5 text-[12.5px] text-muted hover:text-fg aria-selected:bg-surface-2 aria-selected:font-semibold aria-selected:text-fg max-sm:min-h-10"
        >
          {d} days
        </button>
      ))}
    </div>
  );
}

/** Spend per day: one bar a day, its cost (else tokens) on hover; days without use are empty. */
function Days({ groups, days, since }: { groups: Group[]; days: number; since: number }) {
  const [hover, setHover] = useState<number | null>(null);
  const byDay = new Map(groups.map((g) => [Number(g.key), g.usage]));

  const list = Array.from({ length: days }, (_, i) => {
    const day = since + i * DAY;

    return { day, usage: byDay.get(day) ?? zero() };
  });

  const top = Math.max(...list.map((d) => weight(d.usage)), 0);
  const shown = hover === null ? null : list[hover];
  const date = (day: number) => new Date(day * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" });

  return (
    <figure aria-label="Spend per day" className="flex flex-col gap-1.5 rounded-xl border border-line bg-surface px-4 py-3">
      <figcaption className="flex items-baseline gap-2 text-[12.5px] text-muted">
        <span className="flex-1">Per day</span>
        <span className="tabular-nums text-fg-2" aria-live="polite">
          {shown ? `${date(shown.day)}: ${isEmpty(shown.usage) ? "nothing" : usageLabel(shown.usage)}` : ""}
        </span>
      </figcaption>
      <div className="flex h-28 items-end gap-[2px]" onMouseLeave={() => setHover(null)}>
        {list.map((d, i) => {
          const h = top > 0 ? Math.max((weight(d.usage) / top) * 100, isEmpty(d.usage) ? 0 : 3) : 0;

          return (
            <div key={d.day} className="flex h-full min-w-0 flex-1 items-end" onMouseEnter={() => setHover(i)} title={`${date(d.day)}: ${isEmpty(d.usage) ? "nothing" : usageDetail(d.usage)}`}>
              <div className={`w-full rounded-t-[4px] ${hover === i ? "bg-accent" : "bg-accent/70"}`} style={{ height: `${h}%` }} />
            </div>
          );
        })}
      </div>
      <div className="flex justify-between text-[11px] text-subtle tabular-nums">
        <span>{date(since)}</span>
        <span>today</span>
      </div>
    </figure>
  );
}

interface Row {
  key: string;
  name: string;
  usage: TokenUsage;
  onOpen?: () => void;
}

/** A breakdown: its rows the most first, each with its share of the period. */
function Breakdown({ title, rows, total, limit = 8 }: { title: string; rows: Row[]; total: TokenUsage; limit?: number }) {
  const [all, setAll] = useState(false);
  const sorted = [...rows].sort((a, b) => weight(b.usage) - weight(a.usage));
  const shown = all ? sorted : sorted.slice(0, limit);
  const whole = weight(total);

  return (
    <section aria-label={title} className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3">
      <h2 className="text-[11px] tracking-wide text-subtle">{title.toUpperCase()}</h2>
      {sorted.length === 0 ? (
        <p className="text-[12.5px] text-subtle">Nothing in this time.</p>
      ) : (
        <ul className="flex flex-col gap-1.5 text-[13px]">
          {shown.map((r) => (
            <li key={r.key} title={usageDetail(r.usage)} className="flex flex-col gap-0.5">
              <span className="flex items-baseline gap-2">
                {r.onOpen ? (
                  <button type="button" onClick={r.onOpen} className="min-w-0 flex-1 truncate p-0 text-left leading-5 text-fg-2 hover:text-accent hover:underline">
                    {r.name}
                  </button>
                ) : (
                  <span className="min-w-0 flex-1 truncate leading-5 text-fg-2">{r.name}</span>
                )}
                <span className="text-[12px] text-subtle tabular-nums">{compactTokens(tokens(r.usage))}</span>
                <span className="w-16 text-right text-fg tabular-nums">{formatCost(r.usage) ?? "—"}</span>
              </span>
              <span className="h-1 overflow-hidden rounded-full bg-surface-2" aria-hidden="true">
                <span className="block h-full rounded-full bg-accent/70" style={{ width: `${whole > 0 ? (weight(r.usage) / whole) * 100 : 0}%` }} />
              </span>
            </li>
          ))}
        </ul>
      )}
      {sorted.length > limit && (
        <button type="button" onClick={() => setAll(!all)} className="self-start text-[12px] text-muted hover:text-fg-2">
          {all ? "Fewer" : `All ${sorted.length}`}
        </button>
      )}
    </section>
  );
}

/** Per label: what each task with the label used (a task with two labels counts in both). */
function byLabel(tasks: Group[], board: Board | undefined): Row[] {
  const labels = new Map<string, TokenUsage>();
  const tasksById = new Map((board?.tasks ?? []).map((t) => [t.id, t]));

  for (const g of tasks) {
    const task = g.key ? tasksById.get(g.key) : undefined;

    for (const label of task?.labels.length ? task.labels : ["No label"]) labels.set(label, add(labels.get(label) ?? zero(), g.usage));
  }

  return [...labels].map(([label, usage]) => ({ key: label, name: label, usage }));
}

/** A project's page: the period's spend, and where it went. */
function ProjectPage({ projectId }: { projectId: string }) {
  const [days, setDays] = useState(30);
  const since = sinceOf(days);
  const board = useQuery(boardQuery(projectId)).data;
  const people = useQuery(peopleQuery(projectId)).data ?? [];
  const workflows = board?.workflows ?? [];
  const [picked, setPicked] = useState<string | null>(null);
  const flow = workflows.find((w) => w.id === picked) ?? workflows.find((w) => w.is_default) ?? workflows[0];

  const [day, place, task, person, model] = useQueries({
    queries: [usageOf(projectId, "day", since), usageOf(projectId, "place", since, flow?.id), usageOf(projectId, "task", since), usageOf(projectId, "person", since), usageOf(projectId, "model", since)],
  });

  const error = [day, place, task, person, model].find((q) => q.error)?.error;
  const total = sum(day.data ?? []);
  const tasksById = new Map((board?.tasks ?? []).map((t) => [t.id, t]));

  const name = (id: string | null) => {
    const p = people.find((x) => x.id === id);

    return p ? (p.display_name ?? p.username) : id ? "Someone no longer here" : "The server";
  };

  return (
    <div className="mx-auto flex min-h-dvh w-full max-w-4xl flex-col gap-3.5 bg-bg p-4 text-[14px] sm:p-6">
      <div className="flex flex-wrap items-center gap-2">
        <p className="flex-1 text-[13.5px] text-muted">
          {isEmpty(total) ? (
            "Agents used nothing in this time."
          ) : (
            <>
              Agents used <b className="font-semibold text-fg">{usageLabel(total)}</b>
              {formatCost(total) && <> · {compactTokens(tokens(total))} tokens</>} in the last {days} days, at API prices.
            </>
          )}
        </p>
        <Period days={days} onDays={setDays} />
      </div>
      <ErrorText error={error} />
      {day.data && <Days groups={day.data} days={days} since={since} />}
      <div className="grid gap-3 sm:grid-cols-2">
        <div className="flex flex-col gap-2">
          {workflows.length > 1 && (
            <div role="tablist" aria-label="Workflow" className="flex flex-wrap gap-1">
              {workflows.map((w) => (
                <button key={w.id} type="button" role="tab" aria-selected={w.id === flow?.id} onClick={() => setPicked(w.id)} className="rounded-md px-2 py-1 text-[12px] text-muted hover:text-fg aria-selected:bg-surface-2 aria-selected:text-fg max-sm:min-h-10">
                  {w.workflow.name}
                </button>
              ))}
            </div>
          )}
          <Breakdown
            title="By column"
            total={sum(place.data ?? [])}
            rows={(place.data ?? []).map((g) => ({ key: g.key ?? "", name: g.key ? (flow ? placeName(flow.workflow, g.key) : g.key) : "Outside tasks (the assistant)", usage: g.usage }))}
          />
        </div>
        <Breakdown
          title="By task"
          total={total}
          rows={(task.data ?? []).map((g) => {
            const t = g.key ? tasksById.get(g.key) : undefined;

            return { key: g.key ?? "", name: t ? `#${t.number} ${t.title}` : g.key ? "A deleted task" : "Outside tasks (the assistant)", usage: g.usage, onOpen: t ? () => void frame().open(t.id) : undefined };
          })}
        />
        <Breakdown title="By label" total={sum(task.data ?? [])} rows={byLabel((task.data ?? []).filter((g) => g.key), board)} />
        <Breakdown title="By person" total={total} rows={(person.data ?? []).map((g) => ({ key: g.key ?? "", name: name(g.key), usage: g.usage }))} />
        <Breakdown title="By model" total={total} rows={(model.data ?? []).map((g) => ({ key: g.key ?? "", name: g.key || "Unknown", usage: g.usage }))} />
      </div>
      {formatCost(total) && <p className="text-[12px] text-subtle">At API prices: with a subscription, what it would have cost. Days are UTC days.</p>}
    </div>
  );
}

/** A task's tab: what its agents used, by step and by agent. */
function TaskTab({ projectId, taskId }: { projectId: string; taskId: string }) {
  const usage = useQuery(taskUsageQuery(taskId));
  const sessions = useQuery(sessionsQuery(projectId)).data?.sessions ?? [];
  const u = usage.data;

  return (
    <div className="flex min-h-dvh flex-col gap-3 bg-bg p-4 text-[14px]">
      <ErrorText error={usage.error} />
      {u &&
        (isEmpty(u.total) ? (
          <p className="text-[13px] text-subtle">Its agents haven't used anything yet.</p>
        ) : (
          <>
            <p className="text-[13.5px] text-muted" title={usageDetail(u.total)}>
              Its agents used <b className="font-semibold text-fg">{usageLabel(u.total)}</b>
              {formatCost(u.total) && <> · {compactTokens(tokens(u.total))} tokens</>}, at API prices.
            </p>
            <div className="grid gap-3 sm:grid-cols-2">
              <Breakdown title="By step" total={u.total} limit={20} rows={u.by_place.map((p) => ({ key: p.place, name: p.name || "Outside the workflow", usage: p.usage }))} />
              <Breakdown
                title="By agent"
                total={u.total}
                limit={20}
                rows={u.by_session.map((s) => {
                  const session = sessions.find((x) => x.id === s.session_id);

                  return { key: s.session_id, name: session ? `#${session.number} ${session.title ?? session.role ?? ""}`.trim() : "An agent", usage: s.usage, onOpen: session ? () => void frame().go(`/p/${projectId}/sessions/${session.id}`) : undefined };
                })}
              />
            </div>
          </>
        ))}
    </div>
  );
}

/** Outside projects: each of the person's projects, the most spent first. */
function AcrossPage() {
  const [days, setDays] = useState(30);
  const since = sinceOf(days);
  const projects = useQuery(projectsQuery);
  const usages = useQueries({ queries: (projects.data ?? []).map((p) => usageOf(p.id, "model", since)) });
  const rows: Row[] = (projects.data ?? []).map((p, i) => ({ key: p.id, name: p.name, usage: sum(usages[i]?.data ?? []), onOpen: () => void frame().go(`/p/${p.id}/views/usage/project`) }));
  const total = rows.reduce((t, r) => add(t, r.usage), zero());

  return (
    <div className="mx-auto flex min-h-dvh w-full max-w-3xl flex-col gap-3.5 bg-bg p-4 text-[14px] sm:p-6">
      <div className="flex flex-wrap items-center gap-2">
        <p className="flex-1 text-[13.5px] text-muted">
          {isEmpty(total) ? "Your projects' agents used nothing in this time." : <>Your projects' agents used <b className="font-semibold text-fg">{usageLabel(total)}</b> in the last {days} days, at API prices.</>}
        </p>
        <Period days={days} onDays={setDays} />
      </div>
      <ErrorText error={projects.error ?? usages.find((q) => q.error)?.error} />
      <Breakdown title="By project" total={total} limit={50} rows={rows.filter((r) => !isEmpty(r.usage))} />
    </div>
  );
}

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  const stithy = await connect(() => false);
  const project = stithy.project ?? "";

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>{stithy.place === "task" ? <TaskTab projectId={project} taskId={stithy.task ?? ""} /> : stithy.place === "home" ? <AcrossPage /> : <ProjectPage projectId={project} />}</QueryClientProvider>
    </StrictMode>,
  );
}

void start();
