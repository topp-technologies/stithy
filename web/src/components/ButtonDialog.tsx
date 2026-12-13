import { useState, type FormEvent } from "react";
import { LoaderCircle } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";

import type { AgentOverride, HarnessId, ModelPolicy, Step, TaskButton, Workflow, FlowNode } from "../api";
import { modeLabel, startsAsChat } from "../modes";
import { modelName } from "../models";
import { boardQuery, draftsQuery, prCommentsQuery, prefQuery, sessionsQuery, useMoveTask, usePressButton } from "../queries";
import { AgentPicker } from "./AgentPicker";
import { NoRunnerNotice } from "./NoRunner";
import { takesWorkOn, useNothingChanged } from "./TaskCommits";
import { Dialog } from "./Dialog";
import { ModeSelect } from "./ModePicker";
import { ModelPicker } from "./ModelPicker";
import { ProfilePicker } from "./ProfilePicker";
import { Button, ErrorText, Field, Select, Textarea } from "./ui";
import { harnessName, preferredHarness, useHarnesses, harnessOf } from "../harness";
import { taskWorkflow } from "../workflows";
import { chain, entered, firstStage } from "../workflowEdit";

type StartStep = Extract<FlowNode, { type: "start_session" }>;

/** The name of a column of the task's workflow. */
export function useStateName(id: string | null, taskId?: string): string | undefined {
  const { projectId } = useParams({ strict: false });
  const board = useQuery({ ...boardQuery(projectId ?? ""), enabled: !!projectId });
  const data = board.data;

  if (!id || !data) return undefined;
  const task = data.tasks.find((t) => t.id === taskId);
  const workflow = task ? taskWorkflow(data, task) : data.workflow;

  return workflow.states.find((s) => s.id === id)?.name;
}

const actionText = new Map(Object.entries({
  ensure_worktree: "set up a worktree",
  start_session: "start an agent session",
  send_prompt: "send a prompt to the agent",
  set_mode: "change the agent's mode",
  capture_document: "save the agent's answer as a document",
  stop_sessions: "stop the task's sessions",
  record_round: "record the review round",
  commit: "commit everything",
  push: "push the branch",
  open_pull_request: "open the pull request",
  post_replies: "post the replies you approved, if any",
  set_ticket_status: "set the ticket's status",
  run_command: "run a command",
}));

/** "a", "a and b", "a, b and c". */
function list(parts: string[]): string {
  return parts.length < 2 ? (parts[0] ?? "") : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
}

const roleOf = (step: Step): string | null => ("role" in step ? (step.role ?? null) : null);

/**
 * What a button sets off, in a sentence: whose sessions stop, which agent
 * starts. `where`: the column it moves the task to, where agents start.
 * `running`: the roles of the task's live sessions (null: one without a
 * role), when known; stopping what doesn't run isn't mentioned.
 */
export function describeActions(b: TaskButton, where?: string, hasWorktree = false, running?: (string | null)[], noComments = false): string | null {
  const phrases: string[] = [];
  let stopping: (string | null)[] | null = null;

  const flush = () => {
    if (running && stopping) {
      const live = stopping.filter((role) => role === null ? running.length > 0 : running.includes(role));

      stopping = live.length ? live : null;
    }

    if (!stopping) return;

    phrases.push(
      stopping.includes(null)
        ? "stop the task's sessions"
        : `stop the ${list(stopping.map((r) => `${r}'s`))} ${stopping.length > 1 ? "sessions" : "session"}`,
    );
    stopping = null;
  };

  for (const step of b.steps) {
    const role = roleOf(step);

    if (step.type === "stop_sessions") {
      // Stops in a row read as one: "stop the reviewer's and the committer's sessions".
      stopping = [...(stopping ?? []), role];
      continue;
    }

    flush();

    // The task has one already: nothing to say.
    if (step.type === "ensure_worktree" && hasWorktree) continue;

    // Its pull request has no comments: no replies to post.
    if (step.type === "post_replies" && noComments) continue;

    // With a follow-up, a running one carries on instead of a new one starting: "have it go on" fits both.
    if (step.type === "start_session" && role) phrases.push(`${step.follow_up ? `have the ${role} go on` : `start the ${role}`}${where ? ` in ${where}` : ""}`);
    else if (step.type === "send_prompt" && role) phrases.push(`send the ${role} a prompt`);
    else if (step.type === "set_mode" && role) phrases.push(`change the ${role}'s mode`);
    else if (step.type === "run_command") {
      const line = step.command.split("\n").find((l) => l.trim())?.trim() ?? "";
      phrases.push(`run “${step.label ?? "a command"}”${line ? ` (${line.length > 60 ? `${line.slice(0, 60)}…` : line})` : ""}`);
    }
    else phrases.push(actionText.get(step.type) ?? step.type);
  }

  flush();

  if (phrases.length === 0) return null;

  return phrases.length < 3 ? phrases.join(", then ") : `${phrases.slice(0, -1).join(", ")}, then ${phrases.at(-1)}`;
}

/** The roles of the agents that start when a task arrives in `to` from `from`, by the column's own triggers. */
function startsOnArrival(wf: Workflow, to: string, from: string, fromStage: string | null): string[] {
  return entered(wf, to, from, firstStage(wf, to), fromStage)
    .flatMap((trigger) => chain(wf, trigger.id))
    .flatMap((n) => (n.type === "start_session" ? [n.role ?? "agent"] : []));
}

/** Confirms a button press, collecting its input if it asks for one. */
export function ButtonDialog({
  taskId,
  button,
  onClose,
}: {
  taskId: string;
  button: TaskButton | null;
  onClose: () => void;
}) {
  const run = usePressButton();
  const [input, setInput] = useState("");
  const start = button?.steps.find((s): s is StartStep => s.type === "start_session");
  // The workflow's agent settings are defaults; null until the user changes them.
  const [agent, setAgent] = useState<AgentChoice | null>(null);

  // What the dialog said when it was pressed: while it runs, the task moves on and the next
  // step's button would describe itself here instead.
  const [frozen, setFrozen] = useState<Said | null>(null);

  const close = () => {
    setAgent(null);
    setFrozen(null);
    onClose();
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!button) return;
    setFrozen(live);
    run.mutate(
      { taskId, button: button.id, input: input || undefined, agent: start && agent ? changes(start, agent) : undefined },
      {
        onSuccess: () => {
          setInput("");
          close();
        },
        onError: () => setFrozen(null),
      },
    );
  };

  const where = useStateName(button?.to ?? null, taskId);
  const { projectId } = useParams({ strict: false });
  const board = useQuery({ ...boardQuery(projectId ?? ""), enabled: !!projectId }).data;
  const task = board?.tasks.find((t) => t.id === taskId);
  const sessions = useQuery({ ...sessionsQuery(projectId ?? ""), enabled: !!projectId }).data?.sessions;
  const running = sessions?.filter((s) => s.task_id === taskId && s.state !== "exited").map((s) => s.role);
  const posts = !!button?.steps.some((step) => step.type === "post_replies");
  const comments = useQuery({ ...prCommentsQuery(taskId), enabled: posts }).data;
  // Your unsent line comments go along with the text a button asks for, as "Send" would send them.
  const drafts = useQuery({ ...draftsQuery(projectId ?? ""), enabled: !!projectId && !!button?.input }).data;
  // A button that takes the work on (Accept, Push) while the branch changes nothing: it says so.
  const flow = board && task ? taskWorkflow(board, task) : undefined;
  const nothing = useNothingChanged(projectId ?? "", task?.worktree_id, !!button && !button.input && button.to !== task?.state && takesWorkOn(flow, button.to));
  const draftCount = button?.input && task?.worktree_id ? (drafts?.[task.worktree_id] ?? 0) : 0;
  // With nothing to take on, the way out is to finish without it: to the last column, by hand.
  const last = flow?.states.at(-1);
  const finish = nothing && flow?.free_moves && last && last.id !== button?.to && last.id !== task?.state ? last : undefined;
  const move = useMoveTask();

  // Changing the mode needs a running agent (of that role): said before, not as a failure after.
  const modeless =
    !!running &&
    !!button?.steps.some((step) => step.type === "set_mode" && !button.steps.some((x) => x.type === "start_session") && !(step.role ? running.includes(step.role) : running.length > 0));

  const actions = button ? describeActions(button, where, !!task?.worktree_id, running, comments?.length === 0) : null;
  // What the column it moves to starts by itself on arrival: more agents than the button's own.
  // Agents the button starts itself are named once, in its own sentence.
  const own = new Set(button?.steps.flatMap((step) => (step.type === "start_session" ? [roleOf(step) ?? "agent"] : [])));
  const arriving = (button?.to && board && task ? startsOnArrival(taskWorkflow(board, task), button.to, task.state, task.stage) : []).filter((role) => !own.has(role));

  // "Start" alone doesn't say where to: the column is in the title then.
  const live: Said = {
    title: button ? (where && !button.label.toLowerCase().includes(where.toLowerCase()) ? `${button.label} → ${where}` : button.label) : "",
    actions,
    where,
    arriving,
  };

  const { title, actions: said, where: to, arriving: then } = run.isPending && frozen ? frozen : live;

  return (
    <Dialog open={button !== null} onClose={close} title={title}>
      {button && (
        <form onSubmit={submit} className="flex flex-col gap-4">
          {said ? (
            <p className="text-subtle">This will {said}.</p>
          ) : (
            // Nothing else to do (no agents left to stop): it still says where the task goes.
            to && <p className="text-subtle">This moves the task to {to}.</p>
          )}
          {then.length > 0 && (
            <p className="text-subtle">
              In {to}, the workflow then starts {then.length === 1 ? "an agent" : `${then.length} agents`} by itself: {list(then.map((r) => `the ${r}`))}.
            </p>
          )}
          {nothing && (
            <p className="text-fg-2">
              The branch changes nothing yet: there is nothing to commit or push, and the agents it starts will find nothing to do.
              {finish && ` To finish it without them, move it to ${finish.name} instead.`}
            </p>
          )}
          {modeless && <p className="text-waiting">No agent of the task is running: changing its mode will fail. Start one first.</p>}
          {start && <NoRunnerNotice short />}
          {draftCount > 0 && (
            <p className="text-fg-2">
              Your {draftCount === 1 ? "draft comment" : `${draftCount} draft comments`} on the changes go{draftCount === 1 ? "es" : ""} along with it.
            </p>
          )}
          {button.input && (
            <Field label={button.input.label.trim() || "Your text"} htmlFor="button-input">
              <Textarea
                id="button-input"
                rows={3}
                // Grows with what is typed, up to a part of the screen.
                className="field-sizing-content max-h-[40vh] min-h-[5.5rem]"
                autoFocus
                required={button.input.required}
                value={input}
                placeholder={button.input.placeholder ?? undefined}
                onChange={(e) => setInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
                }}
              />
            </Field>
          )}
          {start && (
            <AgentFields
              step={start}
              // A follow-up goes to the agent of that role that is still there: nothing new starts, so nothing to change.
              continues={!!start.follow_up && !!running?.includes(roleOf(start))}
              value={agent}
              onChange={setAgent}
            />
          )}
          <ErrorText error={run.error} onForce={() => run.variables && run.mutate({ ...run.variables, past_gates: true }, { onSuccess: close })} busy={run.isPending} />
          <div className="flex justify-end gap-2">
            <Button onClick={close}>Cancel</Button>
            {finish && task && (
              <Button disabled={move.isPending} onClick={() => move.mutate({ id: task.id, state: finish.id }, { onSuccess: close })}>
                Move to {finish.name} instead
              </Button>
            )}
            <Button type="submit" variant="primary" disabled={run.isPending}>
              {run.isPending && <LoaderCircle size={14} className="animate-spin" aria-hidden="true" />}
              {button.label}
            </Button>
          </div>
        </form>
      )}
    </Dialog>
  );
}

/** What the dialog says about the press. */
interface Said {
  title: string;
  actions: string | null;
  where: string | null | undefined;
  arriving: string[];
}

interface AgentChoice {
  harness: HarnessId;
  profile: string;
  model: string;
  mode: string;
  /** A library agent; "" for none. */
  agent: string;
}

function fromStep(step: StartStep): AgentChoice {
  return { harness: step.harness, profile: step.profile ?? "", model: step.model ?? "", mode: step.mode ?? "", agent: step.agent ?? "" };
}

/** What differs from the step; the daemon keeps the step's value for the rest. */
function changes(step: StartStep, agent: AgentChoice): AgentOverride {
  const before = fromStep(step);
  const changed = (key: "profile" | "model" | "mode" | "agent") => (agent[key] !== before[key] ? agent[key] : undefined);

  return {
    harness: agent.harness !== before.harness ? agent.harness : undefined,
    profile: changed("profile"),
    model: changed("model"),
    mode: changed("mode"),
    agent: changed("agent"),
  };
}

/** The agent the button starts: the workflow's choice, changeable for this press. */
function AgentFields({
  step,
  continues,
  value,
  onChange,
}: {
  step: StartStep;
  continues: boolean;
  value: AgentChoice | null;
  onChange: (agent: AgentChoice | null) => void;
}) {
  const { projectId } = useParams({ strict: false });
  const harnesses = useHarnesses(projectId);
  const policy = useQuery(prefQuery<ModelPolicy>("model_policy")).data?.[step.harness];
  // Without its own model (or a profile's), the step takes the default model.
  const model = step.model ?? (step.profile || step.agent ? null : (policy?.default ?? policy?.allowed?.[0] ?? null));

  if (!value) {
    const parts = [
      step.agent && `the ${step.agent} agent`,
      harnessName(step.harness),
      step.profile && `profile ${step.profile}`,
      model && modelName(model),
      step.mode && `${modeLabel(step.mode)} mode`,
    ].filter(Boolean);

    return (
      <div className="flex flex-wrap items-center gap-2 rounded-lg border border-line bg-surface px-3 py-2">
        <span className="min-w-0 flex-1 text-muted">
          {continues ? (
            <>
              The {roleOf(step) ?? "agent"} carries on <span className="text-fg-2">({parts.slice(step.agent ? 1 : 0).join(" · ")})</span>
            </>
          ) : (
            <>
              Starts <span className="text-fg-2">{parts.join(" · ")}</span>
            </>
          )}
        </span>
        {!continues && <Button onClick={() => onChange(fromStep(step))}>Change</Button>}
      </div>
    );
  }

  const set = (patch: Partial<AgentChoice>) => onChange({ ...value, ...patch });

  return (
    <fieldset className="flex flex-col gap-3 rounded-lg border border-line px-3 pt-1 pb-3">
      <legend className="px-1 text-[12.5px] text-subtle">Agent for this task</legend>
      <Field label="Library agent" htmlFor="bd-agent">
        <AgentPicker
          id="bd-agent"
          projectId={projectId}
          value={value.agent}
          onChange={(agent, spec) =>
            onChange(spec ? { harness: spec.harness, profile: "", model: "", mode: "", agent } : { ...value, agent: "" })
          }
        />
      </Field>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Harness" htmlFor="bd-harness">
          <Select
            id="bd-harness"
            value={value.harness}
            disabled={!!value.agent}
            onChange={(e) => onChange({ harness: harnessOf(e.target.value), profile: "", model: "", mode: "", agent: "" })}
          >
            {(harnesses.data ?? [{ harness: preferredHarness(), installed: true }]).map((h) => (
              <option key={h.harness} value={h.harness} disabled={!h.installed}>
                {harnessName(h.harness)}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Profile" htmlFor="bd-profile">
          <ProfilePicker
            id="bd-profile"
            by="name"
            harness={value.harness}
            value={value.profile}
            onChange={(name) => set({ profile: name })}
          />
        </Field>
        <Field label="Model" htmlFor="bd-model">
          <ModelPicker id="bd-model" harness={value.harness} value={value.model} onChange={(model) => set({ model })} />
        </Field>
        <Field label="Mode" htmlFor="bd-mode">
          <ModeSelect id="bd-mode" harness={value.harness} chat={startsAsChat(value.harness, false)} value={value.mode} onChange={(mode) => set({ mode })} />
        </Field>
      </div>
      <div>
        <Button onClick={() => onChange(null)}>Use the workflow's settings</Button>
      </div>
    </fieldset>
  );
}
