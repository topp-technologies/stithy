import { useMultiUser } from "../../system";
import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";

import { api, type AutomationChecksEvent, type FlowNode, type AutomationRunEnd, type HarnessId, type IssueEvent } from "../../api";
import type { Automation, AutomationSaved } from "./types";
import { flowKinds, type ProjectAction, type ProjectTrigger } from "../../flowKinds";
import { AgentPicker } from "../../components/AgentPicker";
import { usePeople } from "../../components/Assignee";
import { ModelPicker } from "../../components/ModelPicker";
import { ProfilePicker } from "../../components/ProfilePicker";
import { ScheduleField } from "../../components/ScheduleField";
import { IfFields } from "../../components/IfFields";
import { Button, ErrorText, Field, Input, Select, Textarea } from "../../components/ui";
import { harnessName, harnessOf, useHarnesses } from "../../harness";
import { boardQuery, importsQuery } from "../../queries";
import { scheduleLabel } from "../../schedule";
import { actionOf, isStep, isTrigger, triggerOf } from "./flow";
import { testText } from "../../workflowEdit";
import { isPluginKind, pluginAction, pluginSummary, type PluginKind } from "../../plugins";
import { sessionQuery } from "../../auth";
import { displayName } from "../../users";

// The fields of an automation's triggers and steps, for its editor.

export const ISSUE_EVENTS: { event: IssueEvent; label: string }[] = [
  { event: "imported", label: "a new issue is imported" },
  { event: "closed", label: "an issue is closed upstream" },
  { event: "commented", label: "someone comments on an issue" },
];

const CHECKS_EVENTS: { event: AutomationChecksEvent; label: string }[] = [
  { event: "failed", label: "CI goes red" },
  { event: "recovered", label: "CI is back to green after red" },
];

const RUN_ENDS: { end: AutomationRunEnd; label: string }[] = [
  { end: "succeeded", label: "it succeeded" },
  { end: "failed", label: "it failed" },
];

/** The labels of a comma-separated field. */
const labelsOf = (text: string) => text.split(",").map((l) => l.trim()).filter(Boolean);

export const placeholderHint =
  "Placeholders: {{input}} (what was typed for Run now, the webhook's body, the issue or comment, a push's new commit hash, the new tags, the failed checks, what the other automation passed on), {{output}} (what the step before passed on: a command's output, an agent's last answer), {{now}}, {{date}}, {{project.name}}, {{automation.name}}, and with a task {{task.title}}, {{task.number}}, {{task.description}}, {{task.slug}}, {{task.state}} and {{task.stage}}.";

/** A node's second line: what its own fields say, saved or not (a filled-in example is the inspector's); `names` names the automations (and people) a trigger refers to. */
export function nodeLine(n: FlowNode, names?: Map<string, string>): string {
  if (isTrigger(n)) {
    const t = triggerOf(n);

    // Not its title again ("By hand / By hand").
    if (t.type === "manual" && !t.ask?.trim()) return "When you press Run now";

    return triggerText(t, undefined, names);
  }

  if (!isStep(n)) return "";

  if (isPluginKind(n.type)) return pluginSummary(n);
  const a = actionOf(n);

  switch (a.type) {
    case "create_task":
      return a.title.trim() ? `“${a.title.trim()}”` : "No title yet";
    case "start_session":
    case "ask_assistant":
      return a.prompt.trim().split("\n")[0] || "No prompt yet";
    case "run_command":
      return a.command.trim().split("\n")[0] || "No command yet";
    case "if":
      return testText(a.value, a.test, a.pattern || "…");
  }
}

/** What an issue trigger's filters keep, in words; empty without any. */
function issueFilters(t: Extract<ProjectTrigger, { type: "issue" }>, names?: Map<string, string>): string {
  const parts = [
    t.labels.length ? `labelled ${t.labels.join(" or ")}` : "",
    t.not_labels.length ? `not ${t.not_labels.join(" or ")}` : "",
    t.matches?.trim() ? `matching /${t.matches.trim()}/` : "",
    t.assignee ? (t.assignee.type === "unassigned" ? "unassigned" : `assigned to ${names?.get(t.assignee.id) ?? "the person picked"}`) : "",
  ];

  return parts.filter(Boolean).join(", ");
}

/** When it runs, in words; `names`: the project's automations and people by id, for "after another" and an assignee. */
export function triggerText(t: ProjectTrigger, sourceName?: string, names?: Map<string, string>) {
  switch (t.type) {
    case "schedule":
      return scheduleLabel(t.cron);
    case "issue": {
      const events = `When ${ISSUE_EVENTS.flatMap((e) => (t.on.includes(e.event) ? [e.label] : [])).join(", or ")}`;

      const filters = issueFilters(t, names);
      const from = t.source ? `${events}, from ${sourceName ?? "a connection that's gone"}` : events;

      return filters ? `${from} (${filters})` : from;
    }

    case "branch_pushed":
      return `When ${t.remote && t.remote !== "origin" ? `${t.remote}/` : ""}${t.branch} gets new commits`;
    case "webhook":
      return "When its webhook is called";
    case "manual":
      return t.ask?.trim() ? `By hand, asking “${t.ask.trim()}”` : "By hand";
    case "checks": {
      const what = CHECKS_EVENTS.flatMap((e) => (t.on.includes(e.event) ? [e.label] : [])).join(", or ");

      return `When ${what || "CI changes"} on ${t.branch.trim() || "the default branch"}`;
    }

    case "finished":
      return `After ${t.automation ? `“${names?.get(t.automation) ?? "another automation"}”` : "another automation (none picked yet)"}, when ${RUN_ENDS.flatMap((e) => (t.on.includes(e.end) ? [e.label] : [])).join(" or ") || "it ends"}`;
    case "tag":
      return `When a tag ${t.pattern.trim() || "…"} is pushed${t.remote && t.remote !== "origin" ? ` to ${t.remote}` : ""}`;
  }
}

/** A new trigger of each kind, as the editor adds it. */
const triggerMakers = {
  schedule: () => ({ type: "schedule", cron: "0 9 * * 1-5" }),
  issue: () => ({ type: "issue", on: ["imported"], labels: [], not_labels: [] }),
  branch_pushed: () => ({ type: "branch_pushed", branch: "main" }),
  webhook: () => ({ type: "webhook" }),
  manual: () => ({ type: "manual" }),
  checks: () => ({ type: "checks", branch: "", on: ["failed"] }),
  finished: () => ({ type: "finished", on: ["succeeded"] }),
  tag: () => ({ type: "tag", pattern: "v*" }),
} satisfies { [K in ProjectTrigger["type"]]: () => Extract<ProjectTrigger, { type: K }> };

/** A new step of each kind, as the editor adds it. */
const actionMakers = {
  create_task: () => ({ type: "create_task", title: "", description: "", labels: [] }),
  start_session: (harness) => ({ type: "start_session", harness, prompt: "" }),
  run_command: () => ({ type: "run_command", command: "" }),
  ask_assistant: () => ({ type: "ask_assistant", prompt: "" }),
  if: () => ({ type: "if", value: "{{output}}", test: "contains", pattern: "" }),
} satisfies { [K in ProjectAction["type"]]: (harness: HarnessId) => Extract<ProjectAction, { type: K }> };

export const newTrigger = (kind: ProjectTrigger["type"]): ProjectTrigger => triggerMakers[kind]();

/** A step an automation may have: Stithy's own, or a plugin's. */
export type ActionKind = ProjectAction["type"] | PluginKind;

export const newAction = (kind: ActionKind, harness: HarnessId): ProjectAction => (isPluginKind(kind) ? pluginAction(kind) : actionMakers[kind](harness));

export const isProjectTriggerKind = (kind: string): kind is ProjectTrigger["type"] => Object.hasOwn(triggerMakers, kind);

export const isProjectActionKind = (kind: string): kind is ProjectAction["type"] => Object.hasOwn(actionMakers, kind);

export const isActionKind = (kind: string): kind is ActionKind => isProjectActionKind(kind) || isPluginKind(kind);

/** The triggers an automation offers, in the catalog's order. */
export const triggerKinds = (): ProjectTrigger["type"][] => flowKinds("project").flatMap((k) => (k.group === "trigger" && isProjectTriggerKind(k.id) ? [k.id] : []));

/** The steps an automation offers, in the catalog's order. */
export const actionKinds = (): ActionKind[] => flowKinds("project").flatMap((k) => (k.group === "action" && isPluginKind(k.id) ? [k.id] : k.group !== "trigger" && isProjectActionKind(k.id) ? [k.id] : []));

/** A trigger's own fields; a webhook's "Make a new address" once it's saved. */
export function TriggerFields({ projectId, automationId, trigger, onChange: setTrigger, onToken }: {
  projectId: string;
  /** Saved: its webhook can get a new address. */
  automationId?: string;
  trigger: ProjectTrigger;
  onChange: (t: ProjectTrigger) => void;
  onToken: (saved: AutomationSaved) => void;
}) {
  const imports = useQuery({ ...importsQuery(projectId), enabled: trigger.type === "issue" || trigger.type === "checks" });

  const others = useQuery({
    queryKey: ["automations", projectId],
    queryFn: () => api<Automation[]>(`/projects/${projectId}/automations`),
    enabled: trigger.type === "finished",
  });

  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user;
  // A connection to where the code is (its tracker links pull requests) has the checks.
  const forge = imports.data?.sources.some((src) => imports.data.trackers.some((t) => t.id === src.tracker && t.pull_requests));
  const [confirm, setConfirm] = useState(false);

  const newToken = useMutation({
    mutationFn: () => api<AutomationSaved>(`/automations/${automationId ?? ""}/token`, { method: "POST" }),
    onSuccess: (saved) => {
      setConfirm(false);
      onToken(saved);
    },
  });

  return (
    <>
        {trigger.type === "schedule" && <ScheduleField id="automation-schedule" cron={trigger.cron} onChange={(cron) => setTrigger({ type: "schedule", cron })} />}
        {trigger.type === "issue" && (
          <div className="flex flex-col gap-2">
            {ISSUE_EVENTS.map(({ event, label }) => (
              <label key={event} className="flex items-center gap-2 text-fg-2">
                <input
                  type="checkbox"
                  checked={trigger.on.includes(event)}
                  onChange={(e) =>
                    setTrigger({
                      ...trigger,
                      on: e.target.checked
                        ? ISSUE_EVENTS.flatMap((x) => (x.event === event || trigger.on.includes(x.event) ? [x.event] : []))
                        : trigger.on.filter((x) => x !== event),
                    })
                  }
                  className="size-4 accent-[var(--color-accent)]"
                />
                When {label}
              </label>
            ))}
            {(imports.data?.sources.length ?? 0) > 1 && (
              <Field label="From" htmlFor="automation-source">
                <Select id="automation-source" value={trigger.source ?? ""} onChange={(e) => setTrigger({ ...trigger, source: e.target.value || undefined })}>
                  <option value="">Any import</option>
                  {imports.data?.sources.map((src) => (
                    <option key={src.id} value={src.id}>
                      {src.name}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
            <div className="mt-2" />
            <Field label="With a label (any of)" htmlFor="automation-labels" hint="Comma-separated; * matches any text, as in area/*. Empty: any issue.">
              <Input
                id="automation-labels"
                defaultValue={trigger.labels.join(", ")}
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, labels: labelsOf(e.target.value) })}
              />
            </Field>
            <Field label="Without the labels" htmlFor="automation-not-labels">
              <Input
                id="automation-not-labels"
                defaultValue={trigger.not_labels.join(", ")}
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, not_labels: labelsOf(e.target.value) })}
              />
            </Field>
            <Field label="Title or description matches" htmlFor="automation-matches" hint="A regular expression, in any case, such as crash|panic. Empty: any text.">
              <Input
                id="automation-matches"
                value={trigger.matches ?? ""}
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, matches: e.target.value || undefined })}
                className="font-mono"
              />
            </Field>
            <Field label="Assigned to" htmlFor="automation-assignee">
              <Select
                id="automation-assignee"
                value={trigger.assignee ? (trigger.assignee.type === "user" ? trigger.assignee.id : "nobody") : ""}
                onChange={(e) => {
                  const v = e.target.value;

                  setTrigger({ ...trigger, assignee: v === "" ? undefined : v === "nobody" ? { type: "unassigned" } : { type: "user", id: v } });
                }}
              >
                <option value="">Anyone or nobody</option>
                <option value="nobody">Nobody</option>
                {(people ?? (me ? [me] : [])).map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.id === me?.id ? `Me (${displayName(p)})` : displayName(p)}
                  </option>
                ))}
              </Select>
            </Field>
            <p className="text-[12px] text-subtle">From the project's connections (Project settings → Connections), as their syncs see it. The filters look at the issue's task: its labels, title, description and assignee.</p>
            {imports.data?.sources.length === 0 && (
              <p role="status" className="text-[12px] text-waiting">
                This project has no tracker connected yet: it won't run until you add a connection.
              </p>
            )}
          </div>
        )}
        {trigger.type === "branch_pushed" && (
          <div className="flex flex-col gap-2">
            <Field label="Branch" htmlFor="automation-branch">
              <Input
                id="automation-branch"
                value={trigger.branch}
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, branch: e.target.value })}
                className="font-mono"
              />
            </Field>
            <Field label="Remote" htmlFor="automation-remote">
              <Input
                id="automation-remote"
                value={trigger.remote ?? ""}
                placeholder="origin"
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, remote: e.target.value.trim() || undefined })}
                className="font-mono"
              />
            </Field>
            <p className="text-[12px] text-subtle">
              Stithy looks at the branch on the remote (origin when empty) every half minute or so, with the server's own git access. Each new head commit
              runs it once, with the commit's full hash as the input. The first look after saving or resuming only notes where the branch is: pushes made while
              it's paused don't run.
            </p>
          </div>
        )}
        {trigger.type === "manual" && (
          <div className="flex flex-col gap-2">
            <Field label="Ask for (optional)" htmlFor="automation-ask" hint="Run now asks for this text first, such as “The bug report”; it is the run's input, {{input}}.">
              <Input id="automation-ask" value={trigger.ask ?? ""} onChange={(e) => setTrigger({ ...trigger, ask: e.target.value || undefined })} />
            </Field>
            <p className="text-[12px] text-subtle">Nothing starts it by itself: it runs when you press Run now.</p>
          </div>
        )}
        {trigger.type === "checks" && (
          <div className="flex flex-col gap-2">
            {CHECKS_EVENTS.map(({ event, label }) => (
              <label key={event} className="flex items-center gap-2 text-fg-2">
                <input
                  type="checkbox"
                  checked={trigger.on.includes(event)}
                  onChange={(e) =>
                    setTrigger({
                      ...trigger,
                      on: e.target.checked ? CHECKS_EVENTS.flatMap((x) => (x.event === event || trigger.on.includes(x.event) ? [x.event] : [])) : trigger.on.filter((x) => x !== event),
                    })
                  }
                  className="size-4 accent-[var(--color-accent)]"
                />
                When {label}
              </label>
            ))}
            <Field label="Branch" htmlFor="automation-checks-branch">
              <Input
                id="automation-checks-branch"
                value={trigger.branch}
                placeholder="The project's default branch"
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, branch: e.target.value })}
                className="font-mono"
              />
            </Field>
            <p className="text-[12px] text-subtle">
              Every two minutes Stithy asks the project's connection to where its code is (GitHub, GitLab, Bitbucket) for the checks on the branch's newest commit on origin. A new commit whose checks fail runs it once,
              and so does the first green one after red; the input lists the failed checks. The first look after saving or resuming only notes how it stands.
            </p>
            {imports.data && !forge && (
              <p role="status" className="text-[12px] text-waiting">
                This project has no connection to where its code is (Project settings → Connections): it won't run until it has one.
              </p>
            )}
          </div>
        )}
        {trigger.type === "finished" && (
          <div className="flex flex-col gap-2">
            <Field label="After" htmlFor="automation-after">
              <Select id="automation-after" value={trigger.automation ?? ""} onChange={(e) => setTrigger({ ...trigger, automation: e.target.value || undefined })}>
                <option value="">Pick an automation</option>
                {others.data
                  ?.filter((o) => o.id !== automationId)
                  .map((o) => (
                    <option key={o.id} value={o.id}>
                      {o.enabled ? o.name : `${o.name} (paused)`}
                    </option>
                  ))}
              </Select>
            </Field>
            {RUN_ENDS.map(({ end, label }) => (
              <label key={end} className="flex items-center gap-2 text-fg-2">
                <input
                  type="checkbox"
                  checked={trigger.on.includes(end)}
                  onChange={(e) =>
                    setTrigger({ ...trigger, on: e.target.checked ? RUN_ENDS.flatMap((x) => (x.end === end || trigger.on.includes(x.end) ? [x.end] : [])) : trigger.on.filter((x) => x !== end) })
                  }
                  className="size-4 accent-[var(--color-accent)]"
                />
                When {label}
              </label>
            ))}
            <p className="text-[12px] text-subtle">The input is what the other automation's last step passed on, or why it failed. Automations can't start each other in a loop.</p>
          </div>
        )}
        {trigger.type === "tag" && (
          <div className="flex flex-col gap-2">
            <Field label="Tags" htmlFor="automation-tag" hint="* matches any text: v* for every version, v2.* for the 2.x ones.">
              <Input id="automation-tag" value={trigger.pattern} spellCheck={false} onChange={(e) => setTrigger({ ...trigger, pattern: e.target.value })} className="font-mono" />
            </Field>
            <Field label="Remote" htmlFor="automation-tag-remote">
              <Input
                id="automation-tag-remote"
                value={trigger.remote ?? ""}
                placeholder="origin"
                spellCheck={false}
                onChange={(e) => setTrigger({ ...trigger, remote: e.target.value.trim() || undefined })}
                className="font-mono"
              />
            </Field>
            <p className="text-[12px] text-subtle">
              Stithy looks at the remote's tags every half minute or so. New matching tags run it once, with “name commit” per tag as the input; a release on GitHub or GitLab
              comes with its tag. The first look after saving or resuming only notes the tags there are.
            </p>
          </div>
        )}
        {trigger.type === "webhook" && (
          <div className="flex flex-col gap-2 text-[12px] text-subtle">
            <p>It gets an address of its own to call with POST, shown once when you save. The request's body is the input.</p>
            {automationId &&
              (confirm ? (
                <div role="group" aria-label="Make a new address" className="flex flex-wrap items-center gap-2">
                  <span className="text-fg-2">The old address stops working at once.</span>
                  <Button type="button" variant="danger" onClick={() => newToken.mutate()} disabled={newToken.isPending}>
                    Make it
                  </Button>
                  <Button type="button" variant="ghost" onClick={() => setConfirm(false)}>
                    Cancel
                  </Button>
                </div>
              ) : (
                <Button type="button" variant="ghost" onClick={() => setConfirm(true)} className="self-start">
                  Make a new address
                </Button>
              ))}
            <ErrorText error={newToken.error} />
          </div>
        )}
    </>
  );
}

export function ActionFields({
  projectId,
  action,
  runsAs,
  whom = "as you",
  onChange,
}: {
  projectId: string;
  action: ProjectAction;
  /** Whose account the saved command runs as. */
  runsAs: string | null;
  /** Whose account its agents run as, from the one editing's view: "as you", "as its author"… */
  whom?: string;
  onChange: (a: ProjectAction) => void;
}) {
  const board = useQuery(boardQuery(projectId));
  const harnesses = useHarnesses(projectId);
  const multiUser = useMultiUser();

  switch (action.type) {
    case "create_task": {
      const workflows = board.data?.workflows ?? [];
      const workflow = workflows.find((w) => w.id === action.workflow) ?? workflows.find((w) => w.is_default) ?? workflows[0];

      return (
        <>
          <Field label="Title" htmlFor="automation-title" hint={placeholderHint}>
            <Input id="automation-title" value={action.title} onChange={(e) => onChange({ ...action, title: e.target.value })} placeholder="e.g. Triage {{date}}" required />
          </Field>
          <Field label="Description" htmlFor="automation-description">
            <Textarea id="automation-description" rows={3} value={action.description} onChange={(e) => onChange({ ...action, description: e.target.value })} />
          </Field>
          <Field label="Labels" htmlFor="automation-labels" hint="Separated by commas.">
            <Input
              id="automation-labels"
              value={action.labels.join(", ")}
              onChange={(e) =>
                onChange({
                  ...action,
                  labels: e.target.value
                    .split(",")
                    .map((l) => l.trim())
                    .filter(Boolean),
                })
              }
            />
          </Field>
          {workflows.length > 1 && (
            <Field label="Workflow" htmlFor="automation-workflow">
              <Select id="automation-workflow" value={workflow?.id ?? ""} onChange={(e) => onChange({ ...action, workflow: e.target.value || null, state: null })}>
                {workflows.map((w) => (
                  <option key={w.id} value={w.id}>
                    {w.workflow.name}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          <Field label="Column" htmlFor="automation-state" hint="Its “task enters” steps run there, e.g. to start an agent.">
            <Select id="automation-state" value={action.state ?? ""} onChange={(e) => onChange({ ...action, state: e.target.value || null })}>
              <option value="">Where new tasks start</option>
              {workflow?.workflow.states.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Field>
        </>
      );
    }

    case "start_session":
      return (
        <>
          <Field label="Agent" htmlFor="automation-harness">
            <Select id="automation-harness" value={action.harness} onChange={(e) => onChange({ ...action, harness: harnessOf(e.target.value), model: null, profile: null })}>
              {(harnesses.data ?? []).map((h) => (
                <option key={h.harness} value={h.harness}>
                  {harnessName(h.harness)}
                  {h.installed ? "" : " (not installed for you)"}
                </option>
              ))}
              {/* The one it uses, even where this account has none set up (or the list hasn't come). */}
              {!(harnesses.data ?? []).some((h) => h.harness === action.harness) && (
                <option value={action.harness}>
                  {harnessName(action.harness)}
                  {harnesses.data ? " (not installed for you)" : ""}
                </option>
              )}
            </Select>
          </Field>
          <Field label="Library agent" htmlFor="automation-agent">
            <AgentPicker id="automation-agent" projectId={projectId} value={action.agent ?? ""} onChange={(agent) => onChange({ ...action, agent: agent || null })} />
          </Field>
          <Field label="Model" htmlFor="automation-model">
            <ModelPicker id="automation-model" harness={action.harness} value={action.model ?? ""} onChange={(model) => onChange({ ...action, model: model || null })} />
          </Field>
          <Field label="Profile" htmlFor="automation-profile">
            <ProfilePicker id="automation-profile" harness={action.harness} value={action.profile ?? ""} onChange={(profile) => onChange({ ...action, profile: profile || null })} />
          </Field>
          <Field label="Prompt" htmlFor="automation-prompt" hint={placeholderHint}>
            <Textarea id="automation-prompt" rows={4} value={action.prompt} onChange={(e) => onChange({ ...action, prompt: e.target.value })} required />
          </Field>
          <p className="text-[12px] text-subtle">It runs in the project&apos;s checkout, not on a task, {whom}. The step is done when the agent finishes its turn; its last answer goes on as {"{{output}}"}.</p>
        </>
      );
    case "run_command":
      return (
        <>
          <Field label="Command" htmlFor="automation-command" hint="Runs with sh -c in the project's checkout. Placeholders like {{input}} aren't filled in here: on stdin it gets what the step before passed on, else the input; also in $STITHY_PREVIOUS_OUTPUT and $STITHY_INPUT. What it writes to $STITHY_OUTPUT, else its stdout, goes on as {{output}}.">
            <Textarea id="automation-command" rows={3} value={action.command} onChange={(e) => onChange({ ...action, command: e.target.value })} className="font-mono" spellCheck={false} required />
          </Field>
          <Field label="Time limit (minutes)" htmlFor="automation-timeout" hint="At most 120; taking longer counts as failing.">
            <Input
              id="automation-timeout"
              type="number"
              min={1}
              max={120}
              value={action.timeout_minutes ?? 10}
              onChange={(e) => onChange({ ...action, timeout_minutes: e.target.value ? Number(e.target.value) : null })}
            />
          </Field>
          <p className="text-[12px] text-subtle">
            Its output is kept with the run.
            {multiUser
              ? ` A command runs as the user who last changed it${runsAs ? `, now ${runsAs}` : ""}; change it, and it runs as you. It runs on their runner, as them.`
              : " It runs as the server's user."}
          </p>
        </>
      );
    case "ask_assistant":
      return (
        <>
          <Field label="Prompt" htmlFor="automation-prompt" hint={placeholderHint}>
            <Textarea id="automation-prompt" rows={4} value={action.prompt} onChange={(e) => onChange({ ...action, prompt: e.target.value })} required />
          </Field>
          <p className="text-[12px] text-subtle">The assistant on the board gets it in its conversation, e.g. “Sort the new tasks into the right columns”. While it's busy, the step fails.</p>
        </>
      );

    case "if":
      return (
        <IfFields
          id="automation-if"
          value={action}
          onChange={(v) => onChange({ ...action, ...v })}
          valueHint="A template; {{output}} is what the step before passed on, {{input}} what started the run."
        />
      );
  }
}
