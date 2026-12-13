import { useState } from "react";
import { AlertTriangle, ArrowRight, Blocks, Bot, ChevronRight, MousePointerClick, Plus, Signpost } from "lucide-react";

import type { Workflow, FlowNode, WorkflowState } from "../api";
import { buttonTarget, isEntered, isTrigger, nodeStage, nodeTitle, reachable, canLeadTo, choiceTitle, isDecision, leadButtonTo, routeThrough, stageName, stateName } from "../workflowEdit";
import type { StartStep } from "./StepAgent";
import type { Selection } from "./WorkflowCanvas";
import { Button, Input } from "./ui";
import { useSetSkip } from "../queries";
import { harnessName } from "../harness";
import { modeLabel } from "../modes";
import { shortModelName } from "../models";

/** A block's place in the workflow: its index in `origins`, its name, its skip button's caption. */
interface BlockStart {
  at: number;
  name: string;
  skip?: string;
  into: boolean;
}

/** The recorded blocks whose first state, in board order, is `state`: where their skip button is set. */
function blocksStartingIn(wf: Workflow, state: string): BlockStart[] {
  return (wf.origins ?? []).flatMap((o, at) => {
    if (o.kind === "workflow") return [];
    const cols = Object.values(o.place.states);
    const first = wf.states.find((s) => cols.includes(s.id));

    return first?.id === state ? [{ at, name: o.name, skip: o.place.skip, into: o.kind === "builtin" && o.block === "ai_review" }] : [];
  });
}

/** The blocks with a node in `state`, by name. */
function blocksIn(wf: Workflow, state: string): string[] {
  return (wf.origins ?? []).flatMap((o) => (o.kind !== "workflow" && Object.values(o.place.states).includes(state) ? [o.name] : []));
}

/** What an agent is called: the step's name, else its role. */
function agentName(n: StartStep): string {
  if (n.label) return n.label;

  if (n.role) return n.role.charAt(0).toUpperCase() + n.role.slice(1);

  return "Agent";
}

/** When the step runs: what its chain starts on ("Arrives from Plan review"). */
function startsOn(wf: Workflow, id: string): string | null {
  const trigger = wf.nodes.find((n) => isTrigger(n) && reachable(wf, n.id).has(id));

  return trigger ? nodeTitle(wf, trigger) : null;
}

const summaryRow = "flex items-start gap-1.5 rounded-md px-1.5 py-1 text-left hover:bg-surface-2 max-sm:min-h-11";

/**
 * A state at a glance, in the canvas's settings for it: its blocks, the agents
 * it starts and the buttons a task shows there (each opens its step), a skip
 * button for a block that starts here, and what to fix when nothing leads in.
 */
export function LaneSummary({ wf, state, onChange, onSelect }: { wf: Workflow; state: WorkflowState; onChange: (wf: Workflow) => void; onSelect: (s: Selection) => void }) {
  const index = wf.states.indexOf(state);
  const nodes = wf.nodes.filter((n) => n.state === state.id);
  const agents = nodes.filter((n): n is StartStep => n.type === "start_session");
  const taskButtons = nodes.filter((n) => n.type === "button");
  const decisions = nodes.filter(isDecision);
  const blocks = blocksIn(wf, state.id);
  const open = (id: string) => onSelect({ kind: "node", id });
  // A state nothing leads into: a button of the state before that skips it can lead here instead.
  const unreached = !isEntered(wf, state.id);
  const before = wf.states[index - 1];
  const after = wf.states[index + 1];

  // A button, or a trigger (e.g. "merged" into Done): what moves tasks over this column.
  const skipping = unreached
    ? wf.nodes.filter((n) => {
        if (n.state !== before?.id || !(n.type === "button" || isTrigger(n))) return false;
        const to = buttonTarget(wf, n.id);

        if (n.type !== "button") return !!after && to === after.id;

        // One that skips over it, or (the last state) one that leads on, not back, or nowhere yet.
        return after ? to === after.id : to ? wf.states.findIndex((s) => s.id === to) >= index : canLeadTo(wf, n.id);
      })
    : [];

  return (
    <section aria-label="What happens here" className="flex flex-col gap-2.5 text-[12.5px]">
      {blocks.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {blocks.map((b) => (
            <span key={b} className="flex items-center gap-1 rounded-full bg-accent-soft px-2 py-0.5 text-[12px] text-accent" title={`The block ${b}`}>
              <Blocks size={11} aria-hidden="true" /> {b}
            </span>
          ))}
        </div>
      )}

      {agents.length > 0 && (
        <ul aria-label="Agents" className="-mx-1.5 flex flex-col">
          {agents.map((n) => (
            <li key={n.id}>
              <AgentLine wf={wf} step={n} onOpen={() => open(n.id)} />
            </li>
          ))}
        </ul>
      )}

      {decisions.map((n) => (
        <button key={n.id} type="button" onClick={() => open(n.id)} className={`-mx-1.5 ${summaryRow} text-fg-2`}>
          <Signpost size={13} className="mt-0.5 shrink-0 text-muted" aria-hidden="true" />
          <span>
            Decides{n.type === "decide" ? "" : " by a script"}: {n.choices.map(choiceTitle).join(" / ")}
          </span>
        </button>
      ))}

      {taskButtons.length > 0 && (
        <ul aria-label="Buttons" className="-mx-1.5 flex flex-col">
          {taskButtons.map((b) => (
            <li key={b.id}>
              <ButtonLine wf={wf} button={b} onOpen={() => open(b.id)} />
            </li>
          ))}
        </ul>
      )}

      {blocksStartingIn(wf, state.id)
        .filter((b) => !b.into)
        .map((b) => (
          <SkipButton key={b.at} wf={wf} block={b} onChange={onChange} />
        ))}

      {unreached && (
        <div role="note" className="flex flex-col gap-1.5 rounded-lg border border-waiting/40 bg-waiting/5 px-2.5 py-2 text-fg-2">
          <p className="flex items-start gap-1.5">
            <AlertTriangle size={13} className="mt-0.5 shrink-0 text-waiting" aria-hidden="true" />
            {wf.free_moves
              ? "No button or step leads here: tasks only get here when moved by hand."
              : "No button or step leads here, and tasks can't be moved by hand: no task gets here."}
          </p>
          {skipping.map((b) => (
            <button key={b.id} type="button" onClick={() => onChange(routeThrough(wf, b.id, state.id, after?.id))} className="self-start text-left text-accent hover:underline max-sm:min-h-11">
              Make “{b.type === "button" ? b.label || "Button" : nodeTitle(wf, b)}” in {before?.name} lead here
              {b.stages?.length ? ` (${b.stages.map((st) => stageName(wf, b.state, st)).join(", ")})` : ""}
              {/* Said when the fix adds it: the column it skipped to would have no way in left. */}
              {after && !isEntered(leadButtonTo(wf, b.id, state.id), after.id) && `, with a button “${after.name}” here on to it`}
            </button>
          ))}
        </div>
      )}

      {nodes.length === 0 && <p className="text-subtle">Nothing runs here: tasks wait until they are moved on.</p>}
    </section>
  );
}

/**
 * A block's skip button: a second button where people move tasks into the
 * block, that goes around it, wired as deleting the block would be.
 */
function SkipButton({ wf, block, onChange }: { wf: Workflow; block: BlockStart; onChange: (wf: Workflow) => void }) {
  const [text, setText] = useState<string | null>(null);
  const skip = useSetSkip();

  const put = (value: string | undefined) =>
    skip.mutate(
      { workflow: wf, origin: block.at, skip: value },
      {
        onSuccess: (r) => {
          setText(null);
          onChange(r.workflow);
        },
      },
    );

  return (
    <div className="flex flex-col gap-1.5">
      {block.skip ? (
        <p className="flex flex-wrap items-center gap-x-2 text-fg-2">
          <span>
            Skip button: “{block.skip}” goes around {block.name}.
          </span>
          <button type="button" disabled={skip.isPending} onClick={() => put(undefined)} className="text-accent hover:underline max-sm:min-h-11">
            Remove
          </button>
        </p>
      ) : text === null ? (
        <button
          type="button"
          onClick={() => setText(`Skip ${block.name.toLowerCase()}`)}
          title="A second button where tasks come into the block, for tasks that don't need it"
          className="flex items-center gap-1.5 self-start text-muted hover:text-fg max-sm:min-h-11"
        >
          <Plus size={13} aria-hidden="true" /> Add a skip button around {block.name}
        </button>
      ) : (
        <form
          className="flex flex-col gap-1.5 rounded-lg border border-line p-2"
          onSubmit={(e) => {
            e.preventDefault();
            put(text.trim());
          }}
        >
          <label htmlFor={`skip-${block.at}`} className="text-fg-2">
            The skip button's caption
          </label>
          <Input id={`skip-${block.at}`} value={text} autoFocus onChange={(e) => setText(e.target.value)} />
          <p className="text-subtle">It goes where the work would go without {block.name}, next to the button that leads into it.</p>
          <div className="flex gap-2">
            <Button type="submit" disabled={!text.trim() || skip.isPending}>
              Add
            </Button>
            <Button type="button" onClick={() => setText(null)}>
              Cancel
            </Button>
          </div>
        </form>
      )}
      {skip.error && <p className="text-danger">{skip.error.message}</p>}
    </div>
  );
}

/** An agent the state starts: which, when, and whether it is the same agent as elsewhere; it opens its step. */
function AgentLine({ wf, step, onOpen }: { wf: Workflow; step: StartStep; onOpen: () => void }) {
  const stage = nodeStage(wf, step);
  const when = startsOn(wf, step.id);

  const elsewhere = step.role
    ? wf.states
        .filter((s) => s.id !== step.state && wf.nodes.some((n) => n.type === "start_session" && n.state === s.id && n.role === step.role))
        .map((s) => s.name)
    : [];

  // Several of one role in this state (arriving from different places): whether each is the same agent going on.
  const twins = !!step.role && wf.nodes.some((n) => n.id !== step.id && n.type === "start_session" && n.state === step.state && n.role === step.role);
  const role = step.role?.toLowerCase();
  const runs = [step.agent || harnessName(step.harness), step.model && shortModelName(step.model), step.mode && modeLabel(step.mode)].filter(Boolean).join(" · ");

  return (
    <button type="button" onClick={onOpen} className={`w-full ${summaryRow}`}>
      <Bot size={14} className="mt-0.5 shrink-0 text-accent" aria-hidden="true" />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5 font-medium text-fg">
          <span className="truncate">{agentName(step)}</span>
          {stage && <span className="shrink-0 font-normal text-subtle">· {stageName(wf, step.state, stage)}</span>}
        </span>
        {when && <span className="block text-subtle">{when}</span>}
        {/* The planner is the builder too: one agent, several states, so its name is the same in each. */}
        {elsewhere.length > 0 && <span className="block text-subtle">The same agent as in {elsewhere.join(" and ")}</span>}
        {twins && <span className="block text-subtle">{step.follow_up != null ? `Carries on the running ${role}; a new one only if none runs` : `A new ${role} each time`}</span>}
        <span className="block truncate text-muted">{runs}</span>
      </span>
      <ChevronRight size={14} className="mt-0.5 shrink-0 text-subtle" aria-hidden="true" />
    </button>
  );
}

/** A button a task shows in the state, and where it leads; it opens its step. */
function ButtonLine({ wf, button, onOpen }: { wf: Workflow; button: FlowNode; onOpen: () => void }) {
  const to = buttonTarget(wf, button.id);
  const stage = button.stages?.length ? button.stages.map((s) => stageName(wf, button.state, s)).join(", ") : null;

  return (
    <button type="button" onClick={onOpen} className={`w-full items-center ${summaryRow} text-fg-2`}>
      <MousePointerClick size={13} className="shrink-0 text-subtle" aria-hidden="true" />
      <span className="truncate">{button.label || "Button"}</span>
      {to && to !== button.state && (
        <span className="flex shrink-0 items-center gap-1 text-subtle">
          <ArrowRight size={11} aria-hidden="true" /> {stateName(wf, to)}
        </span>
      )}
      {stage && <span className="shrink-0 text-subtle">· {stage}</span>}
    </button>
  );
}
