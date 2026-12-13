// Workflow health's views, in its plugin's frame: the Health panel beside a
// workflow's canvas (place `workflow`, `at` the workflow's id) and its page
// across the person's projects (place `home`). Built by vite.views.config.ts
// with STITHY_VIEWS_OF=workflow-health.

import "../views.css";
import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider, useMutation, useQuery } from "@tanstack/react-query";

import type { TokenUsage } from "../../api";
import { Button, ErrorText, Select, ago } from "../../components/ui";
import { isEmpty, usageDetail, usageLabel } from "../../usage";
import { harnessesQuery } from "../../queries";
import { fields, num, text, type Raw } from "../../parse";
import { connect, frame } from "../frame";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

interface Kind {
  kind: string;
  label: string;
  count: number;
}

interface Place {
  place: string;
  name: string;
  total: number;
  kinds: Kind[];
  tasks: { number: number; id: string }[];
  spells: number;
  median_secs: number | null;
  usage: TokenUsage;
}

interface Entry {
  task: string;
  task_number: number;
  place_name: string;
  label: string;
  detail: string;
  at: number;
}

interface Health {
  workflow_name: string;
  places: Place[];
  recent: Entry[];
  usage_total: TokenUsage;
}

interface Across {
  projects: { id: string; name: string; total: number; cost_usd: number; workflows: { id: string; name: string; total: number; summary: string }[] }[];
}

/** What the plugin answers to a call: its own JSON, as the view asked for it. */
async function call<T>(name: string, args: Raw): Promise<T> {
  // SAFETY: the plugin's own answers, in the shapes src/health.rs makes.
  return (await frame().plugin(name, args)) as T;
}

/** A duration in words: "2 h 10 min", "3 d 4 h", "under a minute". */
function duration(secs: number): string {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);

  if (d) return h ? `${d} d ${h} h` : `${d} d`;

  if (h) return m ? `${h} h ${m} min` : `${h} h`;

  return m ? `${m} min` : "under a minute";
}

const PERIODS = [7, 30, 90];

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

function TaskNumber({ id, number }: { id: string; number: number }) {
  return (
    <button type="button" onClick={() => void frame().open(id)} className="text-accent hover:underline">
      #{number}
    </button>
  );
}

/** One column: what held its tasks up, how long they stay, what agents used there. */
function PlaceCard({ p }: { p: Place }) {
  return (
    <li className={`flex flex-col gap-1 rounded-xl border bg-surface px-3.5 py-3 ${p.total > 0 ? "border-waiting/50" : "border-line"}`}>
      <span className="flex items-baseline gap-2">
        <b className="flex-1 font-semibold">{p.name}</b>
        {p.median_secs !== null && (
          <span className="text-[12.5px] text-subtle" title={`Median of ${p.spells} stays`}>
            {p.spells > 1 ? `usually ${duration(p.median_secs)}` : `once, ${duration(p.median_secs)}`}
          </span>
        )}
      </span>
      {p.kinds.length > 0 ? (
        <span className="text-[13px] text-waiting">{p.kinds.map((k) => `${k.count}× ${k.label}`).join(" · ")}</span>
      ) : (
        <span className="text-[12.5px] text-subtle">no friction</span>
      )}
      <span className="flex flex-wrap items-baseline gap-x-2 text-[12.5px]">
        {p.tasks.map((t) => (
          <TaskNumber key={t.id} id={t.id} number={t.number} />
        ))}
        {!isEmpty(p.usage) && (
          <span className="ml-auto text-fg-2 tabular-nums" title={usageDetail(p.usage)}>
            {usageLabel(p.usage)}
          </span>
        )}
      </span>
    </li>
  );
}

/** Starts the reviewer: an agent of the person's choosing reads the record and proposes a change. */
function Review({ workflowId, projectId }: { workflowId: string; projectId: string }) {
  const harnesses = useQuery(harnessesQuery).data ?? [];
  const installed = harnesses.filter((h) => h.installed);
  const [harness, setHarness] = useState("");
  const review = useMutation({ mutationFn: () => call<Raw>("review", { workflow: workflowId, harness: harness || installed[0]?.harness || null }) });
  const session = fields(review.data ?? null);
  const sessionId = text(session?.id);

  return (
    <section aria-label="Review" className="flex flex-col gap-2.5 border-t border-line pt-3">
      <p className="text-[13px] text-fg-2">An agent reads this and proposes a change to the workflow, or says none is needed. Its proposal waits here in the editor for you to apply.</p>
      {installed.length > 1 && (
        <Select aria-label="Agent" value={harness || installed[0]?.harness} onChange={(e) => setHarness(e.target.value)}>
          {installed.map((h) => (
            <option key={h.harness} value={h.harness}>
              {h.descriptor.name}
            </option>
          ))}
        </Select>
      )}
      {sessionId ? (
        <p role="status" className="text-[13px] text-fg-2">
          Agent #{num(session?.number)} is reviewing it.{" "}
          <button type="button" className="text-accent hover:underline" onClick={() => void frame().go(`/p/${projectId}/sessions/${sessionId}`)}>
            Watch it
          </button>
        </p>
      ) : (
        <Button variant="primary" className="max-sm:min-h-12" onClick={() => review.mutate()} disabled={review.isPending || installed.length === 0}>
          Review this workflow
        </Button>
      )}
      {installed.length === 0 && harnesses.length > 0 && <p className="text-[12px] text-subtle">No coding agent is installed for your account.</p>}
      <ErrorText error={review.error} />
    </section>
  );
}

/** Beside a workflow's canvas: its health, and a review. */
function Panel({ projectId, workflowId }: { projectId: string; workflowId: string }) {
  const [days, setDays] = useState(30);
  const health = useQuery({ queryKey: ["health", workflowId, days], queryFn: () => call<Health>("friction", { workflow: workflowId, days }) });
  const v = health.data;
  const held = v?.places.filter((p) => p.total > 0) ?? [];
  const calm = v?.places.filter((p) => p.total === 0) ?? [];

  return (
    <div className="flex min-h-dvh flex-col gap-3 bg-panel p-4 text-[14px]">
      <div className="flex flex-wrap items-center gap-2">
        <p className="flex-1 text-[13px] text-muted">Where tasks were held up, last {days} days</p>
        <Period days={days} onDays={setDays} />
      </div>
      <ErrorText error={health.error} />
      {v && (
        <>
          {!isEmpty(v.usage_total) && (
            <p className="text-[12.5px] text-fg-2" title={usageDetail(v.usage_total)}>
              Agents used <b className="font-semibold text-fg">{usageLabel(v.usage_total)}</b> on its tasks, at API prices.
            </p>
          )}
          {held.length === 0 ? (
            <p className="text-[13px] text-subtle">Nothing held its tasks up in this time.</p>
          ) : (
            <ul aria-label="Friction by column" className="flex flex-col gap-2">
              {held.map((p) => (
                <PlaceCard key={p.place} p={p} />
              ))}
            </ul>
          )}
          {calm.length > 0 && (
            <details className="text-[13px]">
              <summary className="cursor-pointer text-muted hover:text-fg-2">
                {calm.length} {calm.length === 1 ? "column" : "columns"} without friction
              </summary>
              <ul className="mt-2 flex flex-col gap-2">
                {calm.map((p) => (
                  <PlaceCard key={p.place} p={p} />
                ))}
              </ul>
            </details>
          )}
          {v.recent.length > 0 && (
            <details className="text-[12.5px]">
              <summary className="cursor-pointer text-muted hover:text-fg-2">Every entry</summary>
              <ul className="mt-2 flex flex-col gap-1">
                {v.recent.map((f) => (
                  <li key={`${f.task}-${f.at}-${f.label}`} className="text-fg-2">
                    <span className="text-subtle">{ago(f.at)}</span> <TaskNumber id={f.task} number={f.task_number} /> {f.place_name}: {f.label}
                    {f.detail && <span className="text-subtle"> — {f.detail}</span>}
                  </li>
                ))}
              </ul>
            </details>
          )}
          <Review workflowId={workflowId} projectId={projectId} />
        </>
      )}
    </div>
  );
}

/** Outside projects: every workflow's health in the projects the person sees. */
function AcrossPage() {
  const [days, setDays] = useState(30);
  const across = useQuery({ queryKey: ["across", days], queryFn: () => call<Across>("across", { days }) });
  const open = (project: string, workflow: string) => void frame().go(`/p/${project}/workflow?workflow=${workflow}&panel=workflow-health/health`);

  return (
    <div className="mx-auto flex min-h-dvh w-full max-w-3xl flex-col gap-3.5 bg-bg p-4 text-[14px] sm:p-6">
      <div className="flex flex-wrap items-center gap-2">
        <p className="flex-1 text-[13.5px] text-muted">Where each of your projects' tasks were held up, the most first.</p>
        <Period days={days} onDays={setDays} />
      </div>
      <ErrorText error={across.error} />
      {across.data?.projects.map((p) => (
        <article key={p.id} aria-label={p.name} className={`flex flex-col gap-2 rounded-xl border bg-surface px-4 py-3 ${p.total > 0 ? "border-waiting/50" : "border-line"}`}>
          <div className="flex flex-wrap items-baseline gap-2">
            <b className="flex-1 text-[15px] font-semibold">{p.name}</b>
            <span className="text-[12.5px] text-subtle">
              {p.workflows.length === 0 && "no friction · "}${p.cost_usd.toFixed(2)} of agents
            </span>
          </div>
          {p.workflows.length > 0 && (
            <div className="grid gap-2 sm:grid-cols-2">
              {p.workflows.map((w) => (
                <button key={w.id} type="button" onClick={() => open(p.id, w.id)} className="flex flex-col gap-0.5 rounded-lg border border-line px-3 py-2.5 text-left hover:bg-surface-2">
                  <b className="font-semibold">{w.name}</b>
                  <span className="text-[12.5px] text-waiting">{w.summary}</span>
                </button>
              ))}
            </div>
          )}
        </article>
      ))}
      {across.data?.projects.length === 0 && <p className="text-subtle">You have no projects yet.</p>}
    </div>
  );
}

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  // Its calls go to the plugin by name; the rest of the API as the person looking.
  const stithy = await connect(() => false);
  const projectId = stithy.project ?? "";

  // The plugin recorded something: asked again.
  stithy.on("plugin_changed", () => void qc.invalidateQueries());

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>{stithy.place === "workflow" ? <Panel projectId={projectId} workflowId={stithy.at ?? ""} /> : <AcrossPage />}</QueryClientProvider>
    </StrictMode>,
  );
}

void start();
