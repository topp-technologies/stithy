// Automations' home page: the newest runs of the automations in every
// project the person sees.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { api, type ProjectView } from "../../api";
import { ErrorText, Select, ago } from "../../components/ui";
import { frame } from "../frame";
import { RunBadge, stateLabel, usd } from "./Automations";
import type { AutomationRun, RunState } from "./types";

/** A run as the automations plugin lists it. */
interface RecentRun {
  run: AutomationRun;
  automation: { id: string; name: string };
  project: string;
}

const STATES: RunState[] = ["running", "approval", "failed", "succeeded", "skipped", "declined"];

export function RunsPage() {
  // SAFETY: the plugin's "runs" view call answers automations' `runs` request, a list of RecentRun.
  const runs = useQuery({ queryKey: ["runs"], queryFn: async () => (await frame().plugin("runs")) as RecentRun[], refetchInterval: 30_000 });
  const projects = useQuery({ queryKey: ["projects"], queryFn: () => api<ProjectView[]>("/projects") });
  const [state, setState] = useState<RunState | "">("");
  const [project, setProject] = useState("");
  const names = new Map((projects.data ?? []).map((p) => [p.id, p.name]));
  const seen = [...new Set((runs.data ?? []).map((r) => r.project))].map((id) => [id, names.get(id) ?? "A project"] as const).sort((a, b) => a[1].localeCompare(b[1]));
  const shown = (runs.data ?? []).filter((r) => (!state || r.run.state === state) && (!project || r.project === project));
  const page = (p: string, at?: string) => void frame().go(`/p/${p}/views/automations/automations${at ? `?at=${at}` : ""}`);

  return (
    <div className="flex min-h-full flex-col">
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-3 p-4 sm:p-6">
        <p className="text-[13px] text-subtle">The newest runs of the automations in your projects. Each project's Automations page changes them.</p>
        <div className="flex flex-wrap gap-2">
          <Select aria-label="State" value={state} onChange={(e) => setState(STATES.find((s) => s === e.target.value) ?? "")} className="w-auto">
            <option value="">Every state</option>
            {STATES.map((s) => (
              <option key={s} value={s}>
                {stateLabel(s)}
              </option>
            ))}
          </Select>
          <Select aria-label="Project" value={project} onChange={(e) => setProject(e.target.value)} className="w-auto">
            <option value="">Every project</option>
            {seen.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </Select>
        </div>
        <ErrorText error={runs.error} />
        {runs.isSuccess && shown.length === 0 && <p className="rounded-xl border border-dashed border-line px-4 py-8 text-center text-subtle">No runs to show.</p>}
        <ol aria-label="Runs" className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          {shown.map((r) => (
            <li key={r.run.id} className="flex flex-col gap-1 px-4 py-2.5 text-[13px]">
              <div className="flex flex-wrap items-center gap-2">
                <RunBadge run={r.run} />
                <button type="button" onClick={() => page(r.project, r.automation.id)} className="font-medium text-fg hover:underline">
                  {r.automation.name}
                </button>
                <span className="text-subtle">· {names.get(r.project) ?? "A project"}</span>
                <span className="ml-auto text-subtle" title={new Date(r.run.started_at * 1000).toLocaleString()}>
                  {ago(r.run.started_at)}
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-subtle">
                <span>{r.run.cause}</span>
                {r.run.cost_usd != null && r.run.cost_usd > 0 && <span>{usd(r.run.cost_usd)}</span>}
                {r.run.task_id && (
                  <button type="button" onClick={() => void frame().go(`/p/${r.project}/tasks/${r.run.task_id}`)} className="text-accent hover:underline">
                    Open the task
                  </button>
                )}
                {r.run.session_id && (
                  <button type="button" onClick={() => void frame().go(`/p/${r.project}/sessions/${r.run.session_id}`)} className="text-accent hover:underline">
                    Open the agent
                  </button>
                )}
                {r.run.log && (
                  <button type="button" onClick={() => page(r.project)} className="text-accent hover:underline">
                    Output on its page
                  </button>
                )}
              </div>
              {r.run.error && <p className="text-danger">{r.run.error}</p>}
            </li>
          ))}
        </ol>
      </div>
    </div>
  );
}
