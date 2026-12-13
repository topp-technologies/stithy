import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { ChevronDown, ChevronRight, Copy, Library, Pause, Pencil, Play, Sparkles, Zap } from "lucide-react";

import { api, type Flow } from "../../api";
import { frame, useBar } from "../frame";
import { goAt, goTo } from "./nav";
import { automationsQuery, proposalQuery, runsQuery, useSave } from "./queries";
import type { Automation, AutomationRun, AutomationStep, Panel } from "./types";
import type { ProjectTrigger } from "../../flowKinds";
import { useAgentGroups } from "../../components/AgentStatus";
import { triggerText } from "./Fields";
import { copyText } from "../../clipboard";
import { usePeople } from "../../components/Assignee";
import { AutomationProposalCard } from "./ProposalCard";
import { RunNow } from "./RunNow";
import { Button, ErrorText, ago } from "../../components/ui";
import { harnessName } from "../../harness";
import { useMultiUser } from "../../system";
import { importsQuery } from "../../queries";
import { sessionQuery } from "../../auth";
import { displayName } from "../../users";
import { actionOf, flowLine, inOrder, nodeRef, nodeTitle, stepsOf, triggerOf, triggersOf } from "./flow";

// Automations: work that starts by itself, the automations plugin's page.
// Other plugins add options (its `fields` hook) and lines to an automation
// and to the page (`panels`).

const firstLine = (s: string) => s.split("\n")[0]?.trim() ?? "";

/** Its first trigger and step, and the step's text as a run now would fill it. */
function firstOf(a: Automation) {
  const t = triggersOf(a.flow)[0];
  const s = stepsOf(a.flow)[0];

  const trigger: ProjectTrigger = t ? triggerOf(t) : { type: "webhook" };

  return { trigger, action: s ? actionOf(s) : null, example: (s && a.examples[s.id]) ?? "" };
}

/** What it does, in words, with its placeholders filled in as a run now would. */
function actionText(automation: Automation) {
  const what = actionWords(automation);
  const { action } = firstOf(automation);
  const { runs_as } = automation;

  // A command says it itself; the rest name the person they run as, where one was chosen.
  return runs_as && action?.type !== "run_command" ? `${what} · as ${runs_as}` : what;
}

function actionWords(automation: Automation) {
  const { action: a, example } = firstOf(automation);
  const { runs_as } = automation;
  const text = firstLine(example);

  switch (a?.type) {
    case "create_task":
      return `Creates “${text}”`;
    case "start_session":
      return `Starts ${a.agent ?? harnessName(a.harness)}: ${text}`;
    case "run_command":
      return runs_as ? `Runs as ${runs_as}: ${text}` : `Runs ${text}`;
    case "ask_assistant":
      return `Asks the assistant: ${text}`;
    case "if":
    case undefined:
      return "";
  }
}

/** The automation's running agents that wait for someone (a prompt, a question). */
export function useWaitingAgents() {
  const groups = useAgentGroups();

  return new Set([...groups.waiting, ...groups.theirs].map((g) => g.agent.id));
}

export function stateLabel(state: AutomationRun["state"]) {
  switch (state) {
    case "running":
      return "Running";
    case "succeeded":
      return "Done";
    case "failed":
      return "Failed";
    case "skipped":
      return "Skipped";
    case "approval":
      return "Waits for approval";
    case "declined":
      return "Declined";
  }
}

/** "$1.25", or "<$0.01" as costs show elsewhere (not "$0.00"). */
export const usd = (amount: number) => (amount < 0.01 ? "<$0.01" : `$${amount.toFixed(2)}`);

export function RunBadge({ run, waiting = false }: { run: AutomationRun; waiting?: boolean }) {
  if (waiting && run.state === "running")
    return (
      <span title="Its agent waits for an answer: open it" className="rounded-full bg-waiting-soft px-2 text-[11px] leading-5 text-waiting">
        Needs you
      </span>
    );

  return (
    <span
      className={clsx(
        "rounded-full px-2 text-[11px] leading-5",
        run.state === "failed" && "bg-danger/15 text-danger",
        run.state === "succeeded" && "bg-done/15 text-done",
        run.state === "running" && "bg-accent-soft text-[#ffb98a]",
        (run.state === "skipped" || run.state === "declined") && "bg-surface-2 text-subtle",
        run.state === "approval" && "bg-waiting-soft text-waiting",
      )}
    >
      {stateLabel(run.state)}
    </span>
  );
}

/** A date with the time on the 24-hour clock, as schedules say it ("Mondays at 09:00"). */
const when = (unix: number) => new Date(unix * 1000).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

/** When a run started, as the task's timeline says times (the browser's clock). */
const startedAt = (unix: number) => new Date(unix * 1000).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" });

/** A next run: today, tomorrow or its weekday within the week, else its date. */
const nextWhen = (unix: number) => {
  const at = new Date(unix * 1000);
  const days = Math.round((new Date(at).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86_400_000);
  const time = at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", hour12: false });

  if (days < 0 || days > 6) return when(unix);

  return `${days === 0 ? "today" : days === 1 ? "tomorrow" : at.toLocaleDateString(undefined, { weekday: "short" })} ${time}`;
};

/** What other plugins add, as small links (to where it's changed) or notes. */
export function Panels({ panels }: { panels: Panel[] }) {
  if (panels.length === 0) return null;

  return (
    <span className="flex flex-wrap gap-1">
      {panels.map((p) => {
        const label = `${p.title}: ${p.text}`;
        const link = p.link;

        const Icon = p.icon === "library" ? Library : null;

        return link ? (
          <button
            key={label}
            type="button"
            title={label}
            onClick={() => goTo(link)}
            className="inline-flex min-h-8 max-w-72 items-center gap-1.5 rounded-md border border-line-strong bg-surface px-2.5 text-[12.5px] text-fg-2 hover:bg-surface-2 max-sm:min-h-11"
          >
            {Icon && <Icon size={14} aria-hidden="true" className="shrink-0" />}
            <span className="truncate">{label}</span>
          </button>
        ) : (
          <span key={label} className="max-w-64 truncate rounded border border-line px-1.5 py-0.5 text-[11px] font-normal text-muted">
            {label}
          </span>
        );
      })}
    </span>
  );
}

/** The Automations page: the project's automations, their runs, and a new one. */
export function AutomationsPage({ projectId }: { projectId: string }) {
  const list = useQuery(automationsQuery(projectId));
  const proposal = useQuery(proposalQuery(projectId)).data;
  const pagePanels = useQuery({ queryKey: ["automations", projectId, "panels"], queryFn: () => api<Panel[]>(`/projects/${projectId}/automations/panels`) }).data ?? [];
  // What other plugins add to the page that leads somewhere (the team library) is a button in the bar, beside New automation.
  const links = pagePanels.flatMap((p) => (p.link ? [{ ...p, link: p.link }] : []));

  useBar([...links.map((p, i) => ({ id: `panel-${i}`, label: p.title, icon: p.icon ?? undefined, title: `${p.title}: ${p.text}` })), { id: "market", label: "Marketplace", icon: "store", title: "Ready-made automations in the marketplace" }, { id: "new", label: "New automation", icon: "plus", primary: true }], (id) => {
    const link = links[Number(id.replace("panel-", ""))]?.link;

    if (id === "market") goTo("/marketplace/automations.automation");
    else if (id !== "new" && link) goTo(link);
    else goAt("new");
  });

  return (
    <div className="flex h-full flex-col">
      {/* The page around the frame names it: no title of its own. */}
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 p-4 sm:p-5">
        <Panels panels={pagePanels.filter((p) => !p.link)} />
        <ErrorText error={list.error} />
        {proposal && <AutomationProposalCard key={proposal.created_at} projectId={projectId} proposal={proposal} />}
        {/* What automations are is said once: in the empty state, or above the list once there are some. */}
        {list.data?.length === 0 ? (
          <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-line px-4 py-8 text-center text-subtle">
            <Zap size={22} aria-hidden="true" />
            <p className="text-fg-2">No automations yet</p>
            <p className="max-w-md text-[13px]">
              Work that starts by itself: on a schedule, when the tracker has news, when a branch gets new commits, or when another tool calls a webhook. Work on a task in a column
              belongs in the workflow's own triggers, such as “Waiting longer than”.
            </p>
          </div>
        ) : (
          list.data && (
            <p className="text-[13px] text-subtle">
              Work that starts by itself. For work on a task in a column, use the workflow's own triggers, such as “Waiting longer than”.
            </p>
          )
        )}
        {list.data && (
          <p className="flex flex-wrap items-center gap-x-1.5 text-[13px] text-subtle">
            <Sparkles size={14} className="text-accent" aria-hidden="true" />
            <button type="button" onClick={() => goTo(`/p/${projectId}/assistant`)} className="text-[#ffb98a] hover:underline">
              Ask the assistant
            </button>
            to build one: describe what should happen, and open its proposal in the editor.
          </p>
        )}
        <ul aria-label="Automations" className="flex flex-col gap-3">
          {list.data?.map((a) => (
            <AutomationCard
              key={a.id}
              automation={a}
              projectId={projectId}
              onEdit={() => goAt(a.id)}
            />
          ))}
        </ul>
      </div>
    </div>
  );
}

export function WebhookInfo({ token }: { token: string }) {
  const url = `${frame().origin}/api/plugins/automations/hooks/run/${token}`;
  const [copied, setCopied] = useState(false);

  return (
    <div className="flex flex-col gap-3 text-[13px]">
      <p>Call this address with POST to run it; what you send is its input ({"{{input}}"}). It's shown only now: keep it like a password.</p>
      <code className="rounded-md bg-surface-2 p-2 font-mono text-[12px] break-all select-all">{url}</code>
      <Button type="button" onClick={() => void copyText(url).then(setCopied)} className="self-start">
        <Copy size={14} aria-hidden="true" /> {copied ? "Copied" : "Copy the URL"}
      </Button>
      <code className="rounded-md bg-surface-2 p-2 font-mono text-[12px] break-all select-all">curl -X POST --data 'main is red' {url}</code>
      <p className="text-subtle">Lost it? In the editor, select the webhook and make a new address; the old one stops working.</p>
    </div>
  );
}

function AutomationCard({
  automation: a,
  projectId,
  onEdit,
}: {
  automation: Automation;
  projectId: string;
  onEdit: () => void;
}) {
  const [open, setOpen] = useState(false);
  const save = useSave(projectId);
  // The automations it may run after, by name.
  const all = useQuery(automationsQuery(projectId)).data;
  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user;
  const names = new Map([...(people ?? (me ? [me] : [])).map((p): [string, string] => [p.id, displayName(p)]), ...(all ?? []).map((x): [string, string] => [x.id, x.name])]);

  const triggers = triggersOf(a.flow);
  const steps = inOrder(a.flow);

  const first = firstOf(a);
  const imports = useQuery({ ...importsQuery(projectId), enabled: first.trigger.type === "issue" && first.trigger.source != null });
  const source = first.trigger.type === "issue" ? first.trigger.source : undefined;
  const sourceName = imports.data?.sources.find((s) => s.id === source)?.name;
  const running = a.last_run?.state === "running";
  const waitingAgents = useWaitingAgents();
  const waiting = running && a.last_run?.session_id != null && waitingAgents.has(a.last_run.session_id);

  const toggle = () =>
    save.mutate({ id: a.id, body: { name: a.name, enabled: !a.enabled, flow: a.flow, options: a.options ?? undefined } });

  return (
    <li className={clsx("rounded-xl border border-line bg-surface", !a.enabled && "opacity-70")} aria-label={a.name}>
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2 px-4 py-3">
        <div className="min-w-0 flex-1 basis-60">
          <h2 className="flex items-center gap-2 font-semibold">
            {/* The name opens it too, as a task's title does. */}
            <button type="button" onClick={onEdit} className="text-left hover:text-accent hover:underline">
              {a.name}
            </button>
            {!a.enabled && <span className="rounded-full bg-surface-2 px-2 text-[11px] font-normal text-subtle">Paused</span>}
            <Panels panels={a.panels ?? []} />
          </h2>
          <p className="text-[13px] text-fg-2">
            {triggers.map((t) => triggerText(triggerOf(t), t.type === "issue" && t.source === source ? sourceName : undefined, names)).join(", or ")}
            {a.next_run != null && (
              <span className="text-subtle">
                {" "}
                · next {nextWhen(a.next_run)}
                {a.zone && ` (${a.zone})`}
              </span>
            )}
          </p>
          {steps.length > 1 ? (
            <p className="truncate text-[13px] text-subtle" title={steps.map((n) => `${nodeTitle(n)}: ${a.examples[n.id] ?? ""}`).join("\n")}>
              {flowLine(a.flow, a.examples)}
            </p>
          ) : (
            <p className="truncate text-[13px] text-subtle" title={first.example}>
              {actionText(a)}
            </p>
          )}
          {!a.can_change && <p className="text-[12px] text-subtle">Only its creator, the project's owners and admins change it.</p>}
        </div>
        {a.can_change && (
          <div className="flex items-center gap-1.5">
            <Button variant="ghost" onClick={toggle} disabled={save.isPending} title={a.enabled ? "Pause" : "Resume"}>
              {a.enabled ? <Pause size={15} aria-hidden="true" /> : <Play size={15} aria-hidden="true" />}
              {a.enabled ? "Pause" : "Resume"}
            </Button>
            <RunNow automation={a} icon />
            <Button variant="ghost" onClick={onEdit}>
              <Pencil size={14} aria-hidden="true" /> Edit
            </Button>
          </div>
        )}
      </div>
      {a.last_run?.state === "approval" && <Approval automation={a} run={a.last_run} projectId={projectId} />}
      <ErrorText error={save.error} />
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 border-t border-line px-4 py-2 text-left text-[13px] text-subtle hover:text-fg"
      >
        {open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
        {a.last_run ? (
          <>
            Last run {ago(a.last_run.started_at)} <RunBadge run={a.last_run} waiting={waiting} />
          </>
        ) : (
          "No runs yet"
        )}
      </button>
      {waiting && a.last_run?.session_id && (
        <p className="border-t border-line px-4 py-2 text-[13px] text-fg-2">
          Its agent waits for an answer, e.g. a permission prompt.{" "}
          <SessionLink projectId={projectId} sessionId={a.last_run.session_id}>
            Open the agent
          </SessionLink>
        </p>
      )}
      {open && <RunHistory projectId={projectId} automation={a} waitingAgents={waitingAgents} />}
    </li>
  );
}

function TaskLink({ taskId }: { taskId: string }) {
  return (
    <button type="button" onClick={() => void frame().open(taskId)} className="text-accent hover:underline">
      Open the task
    </button>
  );
}

function SessionLink({ projectId, sessionId, children }: { projectId: string; sessionId: string; children: ReactNode }) {
  return (
    <button type="button" onClick={() => goTo(`/p/${projectId}/sessions/${sessionId}`)} className="text-accent hover:underline">
      {children}
    </button>
  );
}

/** A run that waits for approval, with Approve and Decline for whoever may answer. */
function Approval({ automation: a, run, projectId }: { automation: Automation; run: AutomationRun; projectId: string }) {
  const qc = useQueryClient();

  const answer = useMutation({
    mutationFn: (what: "approve" | "decline") => api<AutomationRun>(`/automation-runs/${run.id}/${what}`, { method: "POST" }),
    onSettled: () => void qc.invalidateQueries({ queryKey: ["automations", projectId] }),
  });

  return (
    <div role="group" aria-label="Approval" className="flex flex-wrap items-center gap-2 border-t border-line bg-waiting-soft/40 px-4 py-2 text-[13px]">
      <span className="text-fg-2">
        {run.cause} {ago(run.started_at)}: waits for approval{a.can_change ? (a.enabled ? "." : ". The automation is paused: resume it to approve the run.") : " by its author, one of the project's owners or an admin."}
      </span>
      {a.can_change && (
        <span className="ml-auto flex gap-1.5">
          <Button variant="primary" onClick={() => answer.mutate("approve")} disabled={answer.isPending || !a.enabled}>
            Approve
          </Button>
          <Button variant="ghost" onClick={() => answer.mutate("decline")} disabled={answer.isPending}>
            Decline
          </Button>
        </span>
      )}
      <ErrorText error={answer.error} />
    </div>
  );
}

function RunHistory({ projectId, automation, waitingAgents }: { projectId: string; automation: Automation; waitingAgents: Set<string> }) {
  const runs = useQuery(runsQuery(projectId, automation.id));

  return (
    <ol aria-label="Runs" className="flex flex-col divide-y divide-line border-t border-line">
      <ErrorText error={runs.error} />
      {runs.data?.length === 0 && <li className="px-4 py-2 text-[13px] text-subtle">No runs yet.</li>}
      {runs.data?.map((r) => (
        <li key={r.id} className="px-4 py-2">
          <RunItem projectId={projectId} automation={automation} run={r} waitingAgents={waitingAgents} />
        </li>
      ))}
    </ol>
  );
}

/** One run: how it went, what came in, its steps and what they made. */
export function RunItem({ projectId, automation, run: r, waitingAgents }: { projectId: string; automation: Automation; run: AutomationRun; waitingAgents: Set<string> }) {
  // "Run now by …" names someone only where several people sign in.
  const several = useMultiUser();

  return (
    <div className="flex flex-col gap-1 text-[13px]">
      <div className="flex flex-wrap items-center gap-2">
        <RunBadge run={r} waiting={r.session_id != null && waitingAgents.has(r.session_id)} />
        <span>{startedAt(r.started_at)}</span>
        <span className="text-subtle">{several ? r.cause : r.cause.replace(/^Run now by \S+/, "Run now")}</span>
        {r.cost_usd != null && r.cost_usd > 0 && <span className="text-subtle">· {usd(r.cost_usd)}</span>}
        {/* With several steps, each links what it made (a run may make several tasks); with one, the run does. */}
        {r.task_id && r.steps.length <= 1 && (
          <TaskLink taskId={r.task_id} />
        )}
        {r.session_id && r.steps.length <= 1 && (
          <SessionLink projectId={projectId} sessionId={r.session_id}>
            {firstOf(automation).action?.type === "ask_assistant" ? "Open the conversation" : "Open the agent"}
          </SessionLink>
        )}
      </div>
      {r.error && <p className="text-danger">{r.error}</p>}
      {r.input && (
        <details>
          <summary className="cursor-pointer text-subtle">What came in</summary>
          <pre className="mt-1 max-h-64 overflow-auto rounded-md bg-surface-2 p-2 font-mono text-[12px] whitespace-pre-wrap">{r.input}</pre>
        </details>
      )}
      {r.steps.length > 1 && <RunSteps projectId={projectId} flow={automation.flow} steps={r.steps} waitingAgents={waitingAgents} />}
      {r.steps.length <= 1 && r.log && (
        <details>
          <summary className="cursor-pointer text-subtle">Output</summary>
          <pre className="mt-1 max-h-64 overflow-auto rounded-md bg-surface-2 p-2 font-mono text-[12px] whitespace-pre-wrap">{r.log}</pre>
        </details>
      )}
    </div>
  );
}

function stepState(s: AutomationStep) {
  switch (s.outcome) {
    case null:
      return { label: "Running", tone: "bg-accent-soft text-[#ffb98a]" };
    case "done":
      return { label: "Done", tone: "bg-done/15 text-done" };
    case "failed":
      return { label: "Failed", tone: "bg-danger/15 text-danger" };
    case "yes":
      return { label: "Yes", tone: "bg-done/15 text-done" };
    case "no":
      return { label: "No", tone: "bg-surface-2 text-subtle" };
    default:
      // A decision's way (automations have none yet).
      return { label: s.outcome, tone: "bg-surface-2 text-subtle" };
  }
}

const refOf = (flow: Flow, id: string) => {
  const n = flow.nodes.find((x) => x.id === id);

  return n ? nodeRef(n) : undefined;
};

/** A run's steps, in the order they started: how each went and what it made. */
function RunSteps({ projectId, flow, steps, waitingAgents }: { projectId: string; flow: Flow; steps: AutomationStep[]; waitingAgents: Set<string> }) {
  return (
    <ol aria-label="Steps" className="flex flex-col gap-1 border-l border-line pl-3">
      {steps.map((s) => {
        const waiting = s.outcome == null && s.session_id != null && waitingAgents.has(s.session_id);
        const { label, tone } = waiting ? { label: "Needs you", tone: "bg-waiting-soft text-waiting" } : stepState(s);

        return (
          <li key={s.id} className="flex flex-col gap-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className={clsx("rounded-full px-2 text-[11px] leading-5", tone)}>{label}</span>
              {/* Named as in the editor, so two "Create a task" steps differ. */}
              <span className="text-fg-2">{refOf(flow, s.node_id) ?? s.label}</span>
              {s.cost_usd != null && s.cost_usd > 0 && <span className="text-subtle">· {usd(s.cost_usd)}</span>}
              {/* Only where the step made it or its agent worked on it: later steps know it too, but didn't touch it. */}
              {s.task_id && ["create_task", "start_session"].includes(flow.nodes.find((n) => n.id === s.node_id)?.type ?? "") && (
                <TaskLink taskId={s.task_id} />
              )}
              {s.session_id && (
                <SessionLink projectId={projectId} sessionId={s.session_id}>
                  Open the agent
                </SessionLink>
              )}
            </div>
            {s.error && <p className="text-danger">{s.error}</p>}
            {(s.log ?? s.output) && (
              <details>
                <summary className="cursor-pointer text-subtle">{s.log ? "Output" : "Passed on"}</summary>
                <pre className="mt-1 max-h-64 overflow-auto rounded-md bg-surface-2 p-2 font-mono text-[12px] whitespace-pre-wrap">{s.log ?? s.output}</pre>
              </details>
            )}
          </li>
        );
      })}
    </ol>
  );
}
