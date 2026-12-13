import { useMultiUser } from "../system";
import { kindIcon } from "../flowIcons";
import { useQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";
import { ArrowDown, ArrowUp, Flag, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import type { BlockResult, PressedBy, Workflow, FlowNode, WorkflowStage } from "../api";
import { boardQuery, importsQuery, useRemoveStates } from "../queries";
import {
  ANY_STATE,
  deleteNodes,
  disconnect,
  isConnected,
  isGate,
  moveState,
  nodeTitle,
  placeKey,
  renameState,
  setNodeState,
  setStages,
  uniqueId,
  stateName,
  prEventLabel,
  branchEventLabel,
  stepKind,
  updateNode,
  buttonTarget as moveTarget,
  addNode,
  canConnect,
  connect,
  outcomesOf,
  replaceKind,
  stepKinds,
  movesApart,
  retargetButton,
  isDecision,
  setChoices,
  wayLabel,
  wayName,
} from "../workflowEdit";
import type { BranchEvent, DecisionChoice, FlowOutcome, PrEvent } from "../gen";
import { outcomeTone, wayWords } from "../flowOutcome";
import { LaneSummary } from "./LaneSummary";
import { StepAgent } from "./StepAgent";
import { PluginTools } from "./PluginTools";
import { useLibraryAgents } from "./AgentPicker";
import { kindItem, kindItemIn, type Selection } from "./WorkflowCanvas";
import { ConnectionPanel, DeleteButton, GoesOnTo, InspectorPanel, groupTone } from "./flow/Inspector";
import { IfFields } from "./IfFields";
import { Button, Field, Input, Select, Textarea } from "./ui";
import { workflowModes } from "../modes";
import { PluginNodeFields } from "./flow/SchemaForm";
import { isPluginKind } from "../plugins";

const templateHint =
  "Placeholders: {{task.title}}, {{task.description}}, {{task.attachments}} (sends the task's files), {{input}}, {{doc.plan}}, {{session.last_message}}, {{pr.url}}, {{pr.comments}} (the pull request comments the user picked to change), {{pr.new_comments}} (those nobody assessed yet), {{project.name}}, {{now}}, {{date}}";

/** Settings of the selected node, state or connection. */
export function WorkflowInspector({
  wf,
  selection,
  onChange,
  onSelect,
}: {
  wf: Workflow;
  selection: Exclude<Selection, null>;
  onChange: (wf: Workflow) => void;
  onSelect: (s: Selection) => void;
}) {
  const close = () => onSelect(null);

  if (selection.kind === "edge") {
    const edge = wf.edges.find((e) => e.from === selection.from && e.to === selection.to);

    return (
      <ConnectionPanel
        from={nodeName(wf, selection.from)}
        to={nodeName(wf, selection.to)}
        on={edge ? edge.on : "done"}
        onClose={close}
        onRemove={() => {
          onChange(disconnect(wf, selection.from, selection.to));
          onSelect(null);
        }}
      />
    );
  }

  if (selection.kind === "lane") {
    const state = wf.states.find((s) => s.id === selection.id);

    if (!state) return null;
    const i = wf.states.indexOf(state);

    return (
      // One per state: a new one (Add column) mounts afresh, so its name takes the focus.
      <InspectorPanel key={state.id} title={state.name.trim() ? `State “${state.name.trim()}”` : "State"} onClose={close}>
        <Field label="Name" htmlFor="state-name">
          <Input
            id="state-name"
            autoFocus={state.name === "New column"}
            onFocus={(e) => e.currentTarget.select()}
            value={state.name}
            onChange={(e) => onChange(renameState(wf, state.id, e.target.value))}
          />
        </Field>
        <LaneSummary wf={wf} state={state} onChange={onChange} onSelect={onSelect} />
        <StagesEditor stages={state.stages ?? []} onChange={(stages) => onChange(setStages(wf, state.id, stages))} />
        <Button disabled={wf.initial === state.id} onClick={() => onChange({ ...wf, initial: state.id })}>
          <Flag size={14} aria-hidden="true" /> {wf.initial === state.id ? "New tasks start here" : "Start new tasks here"}
        </Button>
        <div className="flex gap-2">
          <Button disabled={i === 0} onClick={() => onChange(moveState(wf, state.id, -1))} className="flex-1">
            <ArrowUp size={14} aria-hidden="true" /> Earlier
          </Button>
          <Button disabled={i === wf.states.length - 1} onClick={() => onChange(moveState(wf, state.id, 1))} className="flex-1">
            <ArrowDown size={14} aria-hidden="true" /> Later
          </Button>
        </div>
        <p className="text-[12px] text-subtle">The order of the states is the order a task goes through: the table&apos;s progress and grouping follow it.</p>
        <StateRemoval
          key={state.id}
          wf={wf}
          state={state.id}
          onRemoved={(next) => {
            onChange(next);
            onSelect(null);
          }}
        />
      </InspectorPanel>
    );
  }

  const node = wf.nodes.find((n) => n.id === selection.id);

  if (!node) return null;
  const kind = stepKind(node.type);
  // SAFETY: the fields below change only fields of this node's own type.
  const set = (patch: Partial<FlowNode>) => onChange(updateNode(wf, { ...node, ...patch } as FlowNode));
  const trigger = kind.group === "trigger";
  const targets = (on: FlowOutcome) => wf.edges.filter((e) => e.from === node.id && e.on === on).map((e) => ({ id: e.to, label: nodeName(wf, e.to) }));

  return (
    <InspectorPanel title={kind.label} icon={kindIcon(node.type)} tone={groupTone[kind.group]} round={trigger} onClose={close}>
      <p className="-mt-1 text-[12px] text-subtle">{kind.hint}</p>
      <Field label="Type" htmlFor="node-kind">
        <Select
          id="node-kind"
          value={node.type}
          onChange={(e) => {
            const to = stepKinds().find((k) => k.type === e.target.value);

            if (to) onChange(replaceKind(wf, node.id, to.type));
          }}
        >
          {stepKinds()
            // "Set the stage" only where the column has stages.
            .filter((k) => k.group === kind.group && (k.type !== "set_stage" || node.type === "set_stage" || !!wf.states.find((st) => st.id === node.state)?.stages?.length))
            .map((k) => (
              <option key={k.type} value={k.type}>
                {k.label}
                {k.plugin && ` (from ${k.plugin})`}
              </option>
            ))}
        </Select>
      </Field>
      <Field
        label={node.type === "button" ? "Caption" : "Name"}
        htmlFor="node-label"
        hint={node.type === "button" ? undefined : "Shown on the node and in the task's activity."}
      >
        <Input
          id="node-label"
          required={node.type === "button"}
          value={node.label ?? ""}
          placeholder={node.type === "button" ? "" : nodeTitle(wf, { ...node, label: undefined })}
          onChange={(e) => set({ label: e.target.value || undefined })}
          // A new button's caption is the first thing to change: ready to type over.
          autoFocus={node.type === "button" && node.label === "New button"}
          onFocus={(e) => node.type === "button" && node.label === "New button" && e.currentTarget.select()}
        />
      </Field>
      <StepFields node={node} wf={wf} set={set} onChange={onChange} />
      {trigger && (wf.states.find((s) => s.id === node.state)?.stages?.length ?? 0) > 0 && (
        <StageFilter wf={wf} node={node} onChange={(stages) => set({ stages })} />
      )}
      <Field
        label="Belongs to"
        htmlFor="node-state"
        hint={
          isConnected(wf, node.id)
            ? "It runs while the task is in this state. Changing it moves the whole chain."
            : "It runs while the task is in this state. Changing it moves it to that state's lane."
        }
      >
        <Select id="node-state" value={node.state} onChange={(e) => onChange(setNodeState(wf, node.id, e.target.value))}>
          {wf.states.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
          {!isGate(node) && <option value={ANY_STATE}>Any state</option>}
        </Select>
      </Field>
      <GoesOnTo
        self={node.id}
        outcomes={outcomesOf(node)}
        labelOf={(on) => wayLabel(node, on)}
        targets={targets}
        groups={(on) => [
          { title: wayLabel(node, on), items: stepKinds().filter((k) => k.group === "action").map(kindItem) },
          { title: "Move", items: stepKinds().filter((k) => k.group === "move").map((k) => kindItemIn(wf, node.state, k)) },
          {
            title: "An existing step",
            items: wf.nodes
              .filter((x) => canConnect(wf, node.id, x.id, on))
              .map((x) => ({ ...kindItem(stepKind(x.type)), value: `to:${x.id}`, label: nodeTitle(wf, x) })),
          },
        ]}
        onOpen={(id) => onSelect({ kind: "node", id })}
        onRemove={(_, id) => onChange(disconnect(wf, node.id, id))}
        onPick={(on, v) => {
          if (v.startsWith("to:")) return onChange(connect(wf, node.id, v.slice(3), on));

          const k = stepKinds().find((x) => x.type === v);

          if (!k) return;
          const added = addNode(wf, node.state, k.type, node.id, on);
          onChange(added.wf);
          onSelect({ kind: "node", id: added.id });
        }}
        empty={(on) =>
          on === "failed"
            ? isDecision(node)
              ? "Nothing: when it can't decide, the chain stops and the task stays."
              : "Nothing: a failure here stops the chain, and the task stays."
            : "Nothing: the chain ends here."
        }
      />
      <DeleteButton
        onClick={() => {
          onChange(deleteNodes(wf, [node.id]));
          onSelect(null);
        }}
      >
        Delete {trigger ? "the trigger" : "the step"}
      </DeleteButton>
    </InspectorPanel>
  );
}

/**
 * Deleting a column, reconnected: what moved into it moves where it led.
 * A column of a team block can take the whole block with it.
 */
export function StateRemoval({
  wf,
  state,
  onRemoved,
}: {
  wf: Workflow;
  state: string;
  onRemoved: (wf: Workflow) => void;
}) {
  const remove = useRemoveStates();
  const [asked, setAsked] = useState<{ what: string; result: BlockResult } | null>(null);
  // New captions for buttons that lead elsewhere now, by node id.
  const [captions, setCaptions] = useState<Record<string, string>>({});
  const name = wf.states.find((s) => s.id === state)?.name ?? state;

  const block = blocksOf(wf).find((b) => b.states.includes(state));

  const ask = (what: string, states: string[]) =>
    remove.mutate({ workflow: wf, states: states.filter((s) => wf.states.some((x) => x.id === s)) }, { onSuccess: (result) => setAsked({ what, result }) });

  // The question opens below the fold of a long panel: bring it up, clear of the save bar.
  const question = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (asked) question.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [asked]);

  // A block's only column: deleting it takes the block along.
  const only = block && block.states.length === 1;

  if (asked) {
    const left = new Set(asked.result.workflow.nodes.map((n) => n.id));
    // Named, so an agent's start going along shows (planning's own, say).
    const gone = [...new Set(wf.nodes.filter((n) => !left.has(n.id)).map((n) => nodeName(wf, n.id)))];
    const changed = asked.result.issues.filter((i) => i.node && left.has(i.node));
    // Said of a column, not a step: a move that went because nothing comes after.
    const ofColumns = asked.result.issues.filter((i) => !i.node);
    // The last column gone: there's nowhere for what led into it to lead on to.
    const last = wf.states[wf.states.length - 1]?.id === state;
    const agentGone = wf.nodes.some((n) => !left.has(n.id) && n.type === "start_session");
    // Buttons that lead elsewhere now: their caption may say what they did ("Start planning").

    const buttons = [...new Map(changed.flatMap((i) => {
      const b = buttonOf(wf, i.node!);

      return b ? [[b.id, b] as const] : [];
    })).values()];

    const apply = () => {
      const next = structuredClone(asked.result.workflow);

      for (const n of next.nodes) {
        const caption = captions[n.id]?.trim();

        if (caption) n.label = caption;
      }

      onRemoved(next);
    };

    return (
      <div
        ref={question}
        role="group" aria-label={`Delete ${asked.what}?`}
        className="flex scroll-mb-24 flex-col gap-2 rounded-lg border border-danger/40 bg-danger/5 p-3 text-[13px]">
        <p className="font-medium text-fg">Delete {asked.what}?</p>
        <ul className="flex list-disc flex-col gap-1 pl-4 text-fg-2">
          {gone.length > 0 && <li>Goes with it: {gone.join(", ")}.</li>}
          {agentGone && <li>An agent starts here: no agent starts for this work any more, unless you add “Start an agent” where it goes now.</li>}
          {/* Named with the button it runs after: two chains may move to the same column. */}
          {[
            ...new Set(
              changed.map((issue) => {
                const via = buttonOf(wf, issue.node!);

                return `${nodeName(wf, issue.node!)}${via && via.id !== issue.node ? ` (after “${via.label ?? "Button"}”)` : ""} ${issue.text}`;
              }),
            ),
          ].map((line) => (
            <li key={line}>{line}</li>
          ))}
          {ofColumns.map((issue, i) => (
            <li key={`c${i}`}>{`What in ${wf.states.find((s) => s.id === issue.state)?.name ?? issue.state} ${issue.text}`}</li>
          ))}
          {!last && <li>What led into it leads on to where it led.</li>}
          <li>Its tasks go to the first column.</li>
          <li>Nothing changes until you save the workflow.</li>
        </ul>
        {buttons.map((b) => (
          <Field
            key={b.id}
            label={`Rename the button “${b.label ?? ""}”?`}
            htmlFor={`caption-${b.id}`}
            hint="It leads somewhere else now. Leave it as it is to keep the caption."
          >
            <Input
              id={`caption-${b.id}`}
              value={captions[b.id] ?? b.label ?? ""}
              onChange={(e) => setCaptions((c) => ({ ...c, [b.id]: e.target.value }))}
            />
          </Field>
        ))}
        <div className="flex gap-2">
          <Button variant="danger" onClick={apply}>
            Delete it
          </Button>
          <Button onClick={() => setAsked(null)}>Cancel</Button>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2">
      <Button variant="danger" disabled={wf.states.length === 1 || remove.isPending} onClick={() => ask(only ? `the state “${name}” and its block “${block?.name}”` : `the state “${name}”`, [state])}>
        <Trash2 size={14} aria-hidden="true" /> Delete state
      </Button>
      {block && block.states.length > 1 && block.states.length < wf.states.length && (
        <Button variant="danger" disabled={remove.isPending} onClick={() => ask(`the block “${block.name}”`, block.states)}>
          <Trash2 size={14} aria-hidden="true" /> Delete the block “{block.name}”
        </Button>
      )}
      {remove.error && <p className="text-[12px] text-danger">{remove.error.message}</p>}
      <p className="text-[12px] text-subtle">What led into it leads on to where it led, and its tasks go to the first column. Nothing changes until you save the workflow.</p>
    </div>
  );
}

/** The button whose chain runs node `id`, walking back along the edges. */
function buttonOf(wf: Workflow, id: string): FlowNode | undefined {
  const seen = new Set<string>();
  let at: string | undefined = id;

  while (at && !seen.has(at)) {
    seen.add(at);
    const n = wf.nodes.find((x) => x.id === at);

    if (n?.type === "button") return n;
    at = wf.edges.find((e) => e.to === at)?.from;
  }

  return undefined;
}

/** The blocks in a workflow, recorded or recognised: team blocks, built-in
 * ones, and Planning with Plan review in workflows from before blocks were
 * recorded. */
export function blocksOf(wf: Workflow): { name: string; states: string[] }[] {
  const recorded = (wf.origins ?? []).flatMap((o) => (o.kind === "workflow" ? [] : [{ name: o.name, states: Object.values(o.place.states) }]));
  const taken = new Set(recorded.flatMap((b) => b.states));

  const plans = wf.states.flatMap((s, i) => {
    const suffix = /^planning(.*)$/.exec(s.id)?.[1];
    const next = wf.states[i + 1];

    if (suffix === undefined || next?.id !== `plan_review${suffix}` || taken.has(s.id) || taken.has(next.id)) return [];

    return [{ name: "Plan", states: [s.id, next.id] }];
  });

  return [...recorded, ...plans];
}

function nodeName(wf: Workflow, id: string): string {
  const n = wf.nodes.find((x) => x.id === id);

  return n ? nodeTitle(wf, n) : id;
}

const PRESSED_BY: { id: PressedBy; label: string }[] = [
  { id: "people", label: "People, on the task" },
  { id: "agents", label: "Agents only (e.g. an AI reviewer's verdict)" },
  { id: "both", label: "People and agents" },
];

function Check({ checked, onChange, children }: { checked: boolean; onChange: (v: boolean) => void; children: React.ReactNode }) {
  return (
    <label className="flex items-start gap-2 text-fg-2">
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]"
      />
      <span>{children}</span>
    </label>
  );
}

/** A decision's ways: each a name its connections go by, and for an agent, when to take it. */
function ChoicesField({ wf, node, onChange, withWhen }: { wf: Workflow; node: FlowNode & { choices: DecisionChoice[] }; onChange: (wf: Workflow) => void; withWhen?: boolean }) {
  const ways = node.choices;
  const put = (choices: DecisionChoice[]) => onChange(setChoices(wf, node.id, choices));
  const change = (i: number, patch: Partial<DecisionChoice>) => put(ways.map((c, k) => (k === i ? { ...c, ...patch } : c)));

  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 text-[13px] text-fg-2">Ways it can go</legend>
      <p className="text-[12px] text-subtle">Each way gets its own circle on the node, to connect what follows. Two to eight.</p>
      {ways.map((c, i) => (
        <div key={i} className="flex flex-col gap-1.5 rounded-lg border border-line p-2">
          <div className="flex items-center gap-1.5">
            <span aria-hidden="true" className="size-2 shrink-0 rounded-full" style={{ background: outcomeTone(c.name) }} />
            <Input
              aria-label={`Way ${i + 1}`}
              value={c.name}
              onChange={(e) =>
                change(i, {
                  name: e.target.value
                    .toLowerCase()
                    .replace(/\s+/g, "_")
                    .replace(/[^a-z0-9_-]/g, ""),
                })
              }
              className="font-mono"
            />
            {ways.length > 2 && (
              <button
                type="button"
                aria-label={`Remove the way ${wayWords(c.name)}`}
                onClick={() => put(ways.filter((_, k) => k !== i))}
                className="rounded-md p-1.5 text-subtle hover:bg-surface-2 hover:text-danger max-sm:p-2.5"
              >
                <Trash2 size={14} aria-hidden="true" />
              </button>
            )}
          </div>
          {withWhen && (
            <Input aria-label={`When to take ${wayWords(c.name)}`} placeholder="When to take it, in words" value={c.when ?? ""} onChange={(e) => change(i, { when: e.target.value || undefined })} />
          )}
        </div>
      ))}
      {ways.length < 8 && (
        <button
          type="button"
          onClick={() =>
            put([
              ...ways,
              {
                name: wayName(
                  "way",
                  ways.map((c) => c.name),
                ),
              },
            ])
          }
          className="flex items-center gap-1.5 self-start rounded-md border border-dashed border-line-strong px-2.5 py-1 text-[12.5px] text-subtle hover:border-accent hover:text-fg max-sm:py-2"
        >
          <Plus size={13} aria-hidden="true" /> Add a way
        </button>
      )}
    </fieldset>
  );
}

function StepFields({
  node: n,
  wf,
  set,
  onChange,
}: {
  node: FlowNode;
  wf: Workflow;
  set: (p: Partial<FlowNode>) => void;
  /** Changes beyond the node, e.g. a rename its triggers follow. */
  onChange: (wf: Workflow) => void;
}) {
  // Whom a command runs as matters only where several people sign in.
  const multiUser = useMultiUser();
  const { projectId } = useParams({ strict: false });

  if (isPluginKind(n.type)) return <PluginNodeFields projectId={projectId} node={n} onChange={(node) => onChange(updateNode(wf, node))} />;

  switch (n.type) {
    case "button": {
      // Where it leads is the last "Move the task" of its chain: picked here, without finding that node.
      const to = moveTarget(wf, n.id);

      return (
        <>
          {to ? (
            <Field label="Moves the task to" htmlFor="node-to" hint="The “Move the task” step at the end of its chain; what runs on the way stays.">
              <Select id="node-to" value={to} onChange={(e) => onChange(retargetButton(wf, n.id, e.target.value))}>
                {wf.states.map((st) => (
                  <option key={st.id} value={st.id}>
                    {st.name}
                    {st.id === n.state ? " (stays)" : ""}
                  </option>
                ))}
              </Select>
            </Field>
          ) : movesApart(wf, n.id) ? (
            <p className="text-[12.5px] text-muted">Its branches end differently (in other columns, or one leaves the task where it is): each “Move the task” step says where.</p>
          ) : (
            <p className="text-[12.5px] text-muted">It doesn't move the task: add a “Move the task” step after it to send the task on.</p>
          )}
          <Field label="Pressed by" htmlFor="node-by" hint="People see a button on the task only when it is theirs to press; agents press theirs through their Stithy tools.">
            <Select id="node-by" value={n.by} onChange={(e) => set({ by: PRESSED_BY.find((p) => p.id === e.target.value)?.id ?? "people" })}>
              {PRESSED_BY.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </Select>
          </Field>
          <div className="flex flex-col gap-3 rounded-lg border border-line p-3">
            <Check checked={!!n.input} onChange={(on) => set({ input: on ? { label: "", required: false } : undefined })}>
              Ask for text when pressed (available as {"{{input}}"})
            </Check>
            {n.input && (
              <>
                <Field label="Question" htmlFor="node-input-label">
                  <Input
                    id="node-input-label"
                    value={n.input.label}
                    placeholder="e.g. What should change?"
                    onChange={(e) => set({ input: { ...n.input!, label: e.target.value } })}
                  />
                </Field>
                <Field label="Placeholder" htmlFor="node-input-ph">
                  <Input
                    id="node-input-ph"
                    value={n.input.placeholder ?? ""}
                    onChange={(e) => set({ input: { ...n.input!, placeholder: e.target.value || undefined } })}
                  />
                </Field>
                <Check checked={n.input.required} onChange={(required) => set({ input: { ...n.input!, required } })}>
                  Required
                </Check>
              </>
            )}
          </div>
        </>
      );
    }

    case "entered": {
      const from = n.from ?? [];

      // A state, or one of its stages (as `state:stage`), in board order.
      const places = wf.states.flatMap((st) => [
        ...(st.id !== n.state ? [{ key: st.id, name: st.name, nested: false }] : []),
        ...(st.stages ?? []).map((sg) => ({ key: placeKey(st.id, sg.id), name: `${st.name} · ${sg.name}`, nested: st.id !== n.state })),
      ]);

      return (
        <fieldset className="flex flex-col gap-2 rounded-lg border border-line p-3">
          <legend className="px-1 text-[12.5px] font-medium text-fg-2">Only when the task comes from</legend>
          {places.map((p) => (
            <div key={p.key} className={p.nested ? "pl-5" : ""}>
              <Check
                checked={from.includes(p.key)}
                onChange={(on) => {
                  const next = on ? [...from, p.key] : from.filter((f) => f !== p.key);
                  set({ from: places.map((x) => x.key).filter((k) => next.includes(k)) });
                }}
              >
                {p.name}
              </Check>
            </div>
          ))}
          <p className="text-[12px] text-subtle">
            {from.length ? "Other arrivals, and moves by hand no button covers, don't run it." : "Nothing ticked: it runs however the task arrives."}{" "}
            It gets the input of the button that moved the task ({"{{input}}"}) and the round it recorded.
          </p>
        </fieldset>
      );
    }

    case "set_stage": {
      const stages = wf.states.find((s) => s.id === n.state)?.stages ?? [];

      return stages.length === 0 ? (
        <p className="text-[12px] text-waiting">{stateName(wf, n.state)} has no stages: add them on the state first.</p>
      ) : (
        <Field label="Move the task to the stage" htmlFor="node-stage" hint="It stays in its column; the stage's arrivals run after this chain.">
          <Select id="node-stage" value={n.stage} onChange={(e) => set({ stage: e.target.value })}>
            {!stages.some((s) => s.id === n.stage) && <option value="">Choose a stage</option>}
            {stages.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </Select>
        </Field>
      );
    }

    case "move_to": {
      const stages = wf.states.find((s) => s.id === n.to)?.stages ?? [];

      return (
        <>
          <Field label="Move the task to" htmlFor="node-to">
            <Select id="node-to" value={n.to} onChange={(e) => set({ to: e.target.value, stage: undefined })}>
              {!wf.states.some((s) => s.id === n.to) && <option value="">Choose a state</option>}
              {wf.states.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Field>
          {stages.length > 0 && (
            <Field label="Into the stage" htmlFor="node-to-stage" hint="Where the task starts there; a later stage skips the ones before it.">
              <Select id="node-to-stage" value={n.stage ?? ""} onChange={(e) => set({ stage: e.target.value || undefined })}>
                <option value="">The first ({stages[0]!.name})</option>
                {stages.slice(1).map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </Select>
            </Field>
          )}
        </>
      );
    }

    case "pull_request": {
      const all: PrEvent[] = ["comments", "approved", "merged", "closed", "commits", "checks_failed", "checks_passed"];

      return (
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-[13px] text-muted">Fires on</legend>
          {all.map((e) => (
            <label key={e} className="flex items-center gap-2 text-fg-2">
              <input
                type="checkbox"
                checked={n.on.includes(e)}
                onChange={(ev) => set({ on: ev.target.checked ? all.filter((x) => x === e || n.on.includes(x)) : n.on.filter((x) => x !== e) })}
                className="size-4 accent-[var(--color-accent)]"
              />
              {prEventLabel[e][0]!.toUpperCase() + prEventLabel[e].slice(1)}
            </label>
          ))}
          <p className="text-[12px] text-subtle">
            Stithy looks at the task's pull request every minute while it is in {stateName(wf, n.state)}, through the project's forge
            source (GitHub, GitLab). New comments are kept on the task; others' commits are fetched into its worktree. Checks are
            its newest commit's CI runs: each outcome fires once per commit, and an agent the chain starts is told which checks failed.
          </p>
        </fieldset>
      );
    }

    case "branch": {
      const all: BranchEvent[] = ["behind", "checks_failed", "checks_passed"];

      return (
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-[13px] text-muted">Fires on</legend>
          {all.map((e) => (
            <label key={e} className="flex items-center gap-2 text-fg-2">
              <input
                type="checkbox"
                checked={n.on.includes(e)}
                onChange={(ev) => set({ on: ev.target.checked ? all.filter((x) => x === e || n.on.includes(x)) : n.on.filter((x) => x !== e) })}
                className="size-4 accent-[var(--color-accent)]"
              />
              {branchEventLabel[e][0]!.toUpperCase() + branchEventLabel[e].slice(1)}
            </label>
          ))}
          <p className="text-[12px] text-subtle">
            Stithy looks at the task's branch every minute while it is in {stateName(wf, n.state)}. Behind: the default branch on origin (fetched
            every two minutes) has commits the branch lacks; it fires once per new commit there, and the chain gets the list, e.g. for an agent
            to rebase. Checks: the CI runs on the branch's pushed head, through the project's forge source (GitHub, GitLab), while the task
            has no open pull request (with one, “Pull request activity” tells); each outcome fires once per commit.
          </p>
        </fieldset>
      );
    }

    case "waited":
      return <WaitField minutes={n.minutes} state={stateName(wf, n.state)} onChange={(minutes) => set({ minutes })} />;
    case "commit":
      return (
        <>
          <Field label="Commit message" htmlFor="node-message" hint={`Default: the task's title. ${templateHint}`}>
            <Input id="node-message" value={n.message ?? ""} onChange={(e) => set({ message: e.target.value || undefined })} />
          </Field>
          <p className="text-[12px] text-subtle">
            Commits everything in the task's worktree as one commit, new files included. For commits an agent writes and you check, start an agent
            (as the Pull request block does) instead.
          </p>
        </>
      );
    case "push":
      return (
        <>
          <p className="text-[12px] text-subtle">Uncommitted changes stop it: commit them in an earlier step.</p>
          <Field label="Remote" htmlFor="node-remote" hint="Default: origin">
            <Input id="node-remote" value={n.remote ?? ""} onChange={(e) => set({ remote: e.target.value.trim() || undefined })} className="font-mono" />
          </Field>
          <p className="text-[12px] text-subtle">It pushes as the task's user, with their own git credentials (SSH key or credential helper).</p>
        </>
      );
    case "open_pull_request": {
      const own = n.command != null;

      return (
        <>
          <Field label="Open it" htmlFor="node-pr-how">
            <Select
              id="node-pr-how"
              value={own ? "command" : "forge"}
              onChange={(e) => set({ command: e.target.value === "command" ? "gh pr create --fill" : undefined })}
            >
              <option value="forge">On the project's forge source (GitHub, GitLab)</option>
              <option value="command">With my own command</option>
            </Select>
          </Field>
          {own ? (
            <Field
              label="Command"
              htmlFor="node-pr-command"
              hint="Runs in the task's worktree; the pull request's URL in its output is linked. Only for agents on the daemon's own account."
            >
              <Input id="node-pr-command" value={n.command ?? ""} onChange={(e) => set({ command: e.target.value })} className="font-mono" />
            </Field>
          ) : (
            <>
              <Field label="Title" htmlFor="node-pr-title" hint="Default: the task's title.">
                <Input id="node-pr-title" value={n.title ?? ""} onChange={(e) => set({ title: e.target.value || undefined })} />
              </Field>
              <Field label="Description" htmlFor="node-pr-body" hint={`Default: the builder's summary ({{doc.summary}}), else the task's description. ${templateHint}`}>
                <Textarea id="node-pr-body" rows={5} value={n.body ?? ""} onChange={(e) => set({ body: e.target.value || undefined })} className="font-mono text-[12.5px]" />
              </Field>
              <Field label="Into branch" htmlFor="node-pr-base" hint="Default: the repository's default branch.">
                <Input id="node-pr-base" value={n.base ?? ""} onChange={(e) => set({ base: e.target.value.trim() || undefined })} className="font-mono" />
              </Field>
              <label className="flex items-center gap-2 text-fg-2">
                <input type="checkbox" checked={n.draft} onChange={(e) => set({ draft: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
                As a draft
              </label>
            </>
          )}
          <p className="text-[12px] text-subtle">When the task already has an open pull request, nothing new is opened.</p>
        </>
      );
    }

    case "run_command":
      return (
        <>
          <Field
            label="Command"
            htmlFor="node-command"
            hint="Runs with sh in the task's worktree (the project's folder without one). Exiting with 0 goes on by Then, anything else (or the time limit) by If it fails."
          >
            <Textarea
              id="node-command"
              rows={4}
              value={n.command}
              placeholder="npm test"
              spellCheck={false}
              onChange={(e) => set({ command: e.target.value })}
              className="font-mono text-[12.5px]"
            />
          </Field>
          <Field label="Time limit (minutes)" htmlFor="node-command-timeout" hint="At most 120.">
            <Input
              id="node-command-timeout"
              type="number"
              inputMode="numeric"
              min={1}
              max={120}
              value={n.timeout_minutes ?? 10}
              step={1}
              onChange={(e) => set({ timeout_minutes: e.target.value ? Number(e.target.value) : undefined })}
            />
          </Field>
          <details className="rounded-lg border border-line px-3 py-2 text-[12.5px] text-fg-2">
            <summary className="cursor-pointer text-muted">What the command gets, and passes on</summary>
            <p className="mt-2 text-subtle">
              The command is run as written: placeholders aren't filled in, so nothing from a task can become a command. It gets these
              environment variables instead:
            </p>
            <dl className="mt-2 flex flex-col gap-1.5">
              {commandEnv.map(([name, what]) => (
                <div key={name} className="min-w-0">
                  <dt className="font-mono text-[12px] break-all text-fg">{name}</dt>
                  <dd className="text-subtle">{what}</dd>
                </div>
              ))}
            </dl>
            <p className="mt-2 text-subtle">
              What it writes to the file <code className="font-mono">$STITHY_OUTPUT</code>, else what it prints (failed: the end of its output), is
              what the steps after it get as <code className="font-mono">{"{{output}}"}</code>. Its whole output is saved on the task.
            </p>
          </details>
          <p className="text-[12px] text-subtle">
            It runs as the server's user, in the project's sandbox when its agents have one.
            {multiUser && " It runs on the runner of whoever last changed the command, no matter who presses the button."}
          </p>
        </>
      );
    case "if":
      return (
        <IfFields
          id="node-if"
          value={n}
          onChange={(v) => set(v)}
          valueHint="A template: {{output}} is what the step before passed on (a command's result, a failed step's error), {{input}} what started the chain, {{task.title}} and the others."
        />
      );

    case "checks_passed":
      return (
        <>
          <Field label="Says when it refuses" htmlFor="node-gate-message" hint="Instead of what CI said, e.g. which checks failed.">
            <Input id="node-gate-message" value={n.message ?? ""} placeholder="test failed on 4f1c2e0" onChange={(e) => set({ message: e.target.value || undefined })} />
          </Field>
          <LetThrough on={n.let_through} onChange={(let_through) => set({ let_through })} what="no forge, not pushed, CI unreachable or slower than 30 s" />
          <GateNote wf={wf} state={n.state} />
        </>
      );
    case "require":
      return (
        <>
          <IfFields
            id="node-require"
            value={n}
            onChange={(v) => set(v)}
            valueHint="A template: {{doc.summary}} is the task's summary document (any document by its name), {{task.title}} and the others."
            gate
          />
          <label className="flex items-center gap-2 text-[13px] text-fg-2">
            <input type="checkbox" checked={n.not} onChange={(e) => set({ not: e.target.checked })} /> Must not pass the test (e.g. isn't empty)
          </label>
          <Field label="Says when it refuses" htmlFor="node-gate-message" hint="Else it says what it wants, e.g. “doc.summary is empty”.">
            <Input id="node-gate-message" value={n.message ?? ""} onChange={(e) => set({ message: e.target.value || undefined })} />
          </Field>
          <GateNote wf={wf} state={n.state} />
        </>
      );

    case "decide":
      return (
        <>
          <StepAgent id="node-agent" step={n} onChange={set} noMode />
          <Field label="What it decides" htmlFor="node-prompt" hint={`${templateHint} It sees the task's changes and documents and changes nothing.`}>
            <Textarea id="node-prompt" rows={4} value={n.prompt} onChange={(e) => set({ prompt: e.target.value })} className="font-mono text-[12.5px]" />
          </Field>
          <ChoicesField wf={wf} node={n} onChange={onChange} withWhen />
          <p className="text-[12px] text-subtle">
            It goes on by the way the agent takes, with its reason as {"{{output}}"}; by If it fails when it can't decide (it's asked once more first).
          </p>
        </>
      );
    case "decide_by_script":
      return (
        <>
          <Field
            label="Command"
            htmlFor="node-command"
            hint="Runs with sh in the task's worktree, like Run a command. The first line it writes to $STITHY_OUTPUT, else prints, names the way. Exiting with an error, the time limit or another name go on by If it fails."
          >
            <Textarea id="node-command" rows={4} value={n.command} spellCheck={false} onChange={(e) => set({ command: e.target.value })} className="font-mono text-[12.5px]" />
          </Field>
          <ChoicesField wf={wf} node={n} onChange={onChange} />
          <Field label="Time limit (minutes)" htmlFor="node-command-timeout" hint="At most 120.">
            <Input
              id="node-command-timeout"
              type="number"
              inputMode="numeric"
              min={1}
              max={120}
              value={n.timeout_minutes ?? 10}
              step={1}
              onChange={(e) => set({ timeout_minutes: e.target.value ? Number(e.target.value) : undefined })}
            />
          </Field>
          <p className="text-[12px] text-subtle">
            It runs as the server's user, in the project's sandbox when its agents have one.
            {multiUser && " It runs on the runner of whoever last changed the command."}
          </p>
        </>
      );
    case "set_ticket_status":
      return <TicketStatusField status={n.status} onChange={(status) => set({ status })} />;
    case "post_replies":
      return (
        <p className="text-[12px] text-subtle">
          Posts the replies the user approved on the task's Pull request panel: to comments only answered, and to those handed to the builder
          once their change is pushed ({"{{commit}}"} in a reply is the pushed commit). Skipped comments get none.
        </p>
      );
    case "ensure_worktree":
      return (
        <>
          <Field label="Worktree and branch name" htmlFor="node-wt-name" hint="Default: task-{{task.number}}-{{task.slug}}">
            <Input id="node-wt-name" value={n.name ?? ""} onChange={(e) => set({ name: e.target.value || undefined })} />
          </Field>
          <Field label="Branch off" htmlFor="node-wt-base" hint="Default: the project's main branch">
            <Input id="node-wt-base" value={n.base ?? ""} onChange={(e) => set({ base: e.target.value || undefined })} />
          </Field>
        </>
      );
    case "start_session":
      return (
        <>
          <StepAgent id="node-agent" step={n} onChange={set} />
          <Field
            label="Role"
            htmlFor="node-role"
            hint="E.g. builder or reviewer. Later steps and agent triggers can pick this agent by its role."
          >
            <Input
              id="node-role"
              value={n.role ?? ""}
              placeholder="optional"
              onChange={(e) => set({ role: e.target.value.trim() || undefined })}
              className="font-mono"
            />
          </Field>
          <Field label="First prompt" htmlFor="node-prompt" hint={templateHint}>
            <Textarea
              id="node-prompt"
              rows={8}
              value={n.prompt}
              onChange={(e) => set({ prompt: e.target.value })}
              className="font-mono text-[12.5px]"
            />
          </Field>
          {n.role && (
            <label className="flex items-start gap-2.5 text-[13px]">
              <input
                type="checkbox"
                checked={n.follow_up != null}
                onChange={(e) => set({ follow_up: e.target.checked ? "{{round.previous}}" : undefined })}
                className="mt-0.5 size-4 accent-[var(--color-accent)]"
              />
              <span>
                Reuse a running {n.role}
                <span className="block text-[12px] text-subtle">If the task's {n.role} is still running, it gets the prompt below instead of a new agent starting; it keeps what it knows.</span>
              </span>
            </label>
          )}
          {n.role && n.follow_up != null && (
            <Field label={`Prompt for the running ${n.role}`} htmlFor="node-follow-up" hint={templateHint}>
              <Textarea
                id="node-follow-up"
                rows={6}
                value={n.follow_up}
                onChange={(e) => set({ follow_up: e.target.value })}
                className="font-mono text-[12.5px]"
              />
            </Field>
          )}
          <label className="flex items-start gap-2.5 text-[13px]">
            <input
              type="checkbox"
              checked={!!n.wait}
              onChange={(e) => set({ wait: e.target.checked || undefined })}
              className="mt-0.5 size-4 accent-[var(--color-accent)]"
            />
            <span>
              Go on when its turn ends
              <span className="block text-[12px] text-subtle">
                {n.wait
                  ? "Then goes on with its answer as {{output}} once it has finished; If it fails, when it says it couldn't or exits. While it asks you something, the chain waits."
                  : "Off, Then goes on as soon as it has started."}
              </span>
            </span>
          </label>
          <StepTools agent={n.agent} value={n.leave_out ?? []} onChange={(leave_out) => set({ leave_out: leave_out.length ? leave_out : undefined })} />
        </>
      );
    case "set_mode":
      return (
        <>
        <RoleField value={n.role} onChange={(role) => set({ role })} />
        <Field
          label="Mode"
          htmlFor="node-mode"
          hint="For the task's newest running agent. Claude switches as with Shift+Tab, and fails while it shows a question. pi plans in Plan and works in its Default mode for the others."
        >
          <Select id="node-mode" value={n.mode} onChange={(e) => set({ mode: e.target.value })}>
            {workflowModes().map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}: {m.description.toLowerCase()}
              </option>
            ))}
          </Select>
        </Field>
        </>
      );
    case "send_prompt":
      return (
        <>
          <RoleField value={n.role} onChange={(role) => set({ role })} />
          <Field label="Prompt" htmlFor="node-prompt" hint={templateHint}>
            <Textarea
              id="node-prompt"
              rows={8}
              value={n.prompt}
              onChange={(e) => set({ prompt: e.target.value })}
              className="font-mono text-[12.5px]"
            />
          </Field>
          <Field label="At most this often per agent" htmlFor="node-at-most" hint="Empty: every time. 1 makes it a one-time reminder.">
            <Input
              id="node-at-most"
              type="number"
              min={1}
              value={n.at_most ?? ""}
              onChange={(e) => set({ at_most: e.target.value ? Math.max(1, Number(e.target.value)) : undefined })}
            />
          </Field>
        </>
      );
    case "capture_document":
      return (
        <>
          <RoleField value={n.role} onChange={(role) => set({ role })} />
          <Field
            label="Document name"
            htmlFor="node-doc"
            hint="Shown as a tab on the task; use it in prompts as {{doc.<name>}}. Skipped if the agent already saved it."
          >
            <Input id="node-doc" value={n.name} onChange={(e) => set({ name: e.target.value })} />
          </Field>
        </>
      );
    case "stop_sessions":
      return <RoleField value={n.role} onChange={(role) => set({ role })} />;
    case "agent_finished":
    case "agent_failed":
    case "agent_waiting":
    case "session_exited":
      return (
        <>
          <RoleField value={n.role} onChange={(role) => set({ role })} trigger />
          {n.type === "agent_failed" && (
            <p className="text-[12px] text-subtle">
              The agent said so with its Stithy tool <code>report_failure</code>, and why is the input ({"{{input}}"}). Its “Agent finished” doesn&apos;t fire then, so
              without this the task stays where it is.
            </p>
          )}
          <p className="text-[12px] text-subtle">
            {n.state === ANY_STATE ? "In “Any state”, it fires whatever state the task is in." : `Fires only while the task is in ${stateName(wf, n.state)}.`}
          </p>
        </>
      );
    case "record_round":
      return (
        <>
          <Field label="Verdict" htmlFor="node-verdict">
            <Select id="node-verdict" value={n.verdict} /* SAFETY: the options are the two verdicts. */ onChange={(e) => set({ verdict: e.target.value as "changes" | "approved" })}>
              <option value="changes">Changes requested: back to the builder</option>
              <option value="approved">Approved</option>
            </Select>
          </Field>
          <Field
            label="Round limit"
            htmlFor="node-limit"
            hint="At this many rounds of changes in a row, the task goes to the state below instead and the rest of the chain is skipped."
          >
            <Input
              id="node-limit"
              type="number"
              min={1}
              value={n.limit ?? ""}
              onChange={(e) => set({ limit: e.target.value ? Math.max(1, Number(e.target.value)) : undefined })}
            />
          </Field>
          <Field label="At the limit, hand over to" htmlFor="node-then">
            <Select
              id="node-then"
              value={n.then ? placeKey(n.then, n.then_stage) : ""}
              onChange={(e) => {
                const [then, stage] = e.target.value.split(":");
                // oxlint-disable-next-line unicorn/no-thenable -- `then` is the node's field (who takes over), not a promise.
                set({ then: then || undefined, then_stage: stage || undefined });
              }}
            >
              <option value="">Nobody: keep going</option>
              {wf.states.flatMap((s) => [
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>,
                ...(s.stages ?? []).map((st) => (
                  <option key={`${s.id}:${st.id}`} value={placeKey(s.id, st.id)}>
                    {s.name} · {st.name}
                  </option>
                )),
              ])}
            </Select>
          </Field>
          <Field label="Loop name" htmlFor="node-loop" hint="Rounds are counted per loop; a workflow with one review loop keeps “review”.">
            <Input id="node-loop" value={n.loop} onChange={(e) => set({ loop: e.target.value })} className="font-mono" />
          </Field>
          <p className="text-[12px] text-subtle">
            The written review is the button's input ({"{{input}}"}). Prompts can use {"{{round.number}}"}, {"{{round.limit}}"},{" "}
            {"{{round.review}}"}, {"{{round.comments}}"} and, for the next reviewer, {"{{round.previous}}"}.
          </p>
        </>
      );
    default:
      return n.state === ANY_STATE ? (
        <p className="text-[12px] text-subtle">In “Any state”, it fires whatever state the task is in.</p>
      ) : (
        <p className="text-[12px] text-subtle">Fires only while the task is in {stateName(wf, n.state)}.</p>
      );
  }
}

/** The environment of a "Run a command" step. */
const commandEnv: [string, string][] = [
  ["STITHY_INPUT", "the chain's input, e.g. the button's text; also on stdin"],
  ["STITHY_TASK_NUMBER", "the task's number"],
  ["STITHY_TASK_TITLE", "its title"],
  ["STITHY_TASK_DESCRIPTION", "its description"],
  ["STITHY_TASK_STATE", "its state's id"],
  ["STITHY_TASK_LABELS", "its labels, comma separated"],
  ["STITHY_BRANCH", "its branch"],
  ["STITHY_WORKTREE", "the folder it runs in"],
  ["STITHY_PROJECT", "the project's name"],
  ["STITHY_DOC_PLAN", "a task document, here the plan (STITHY_DOC_<NAME>)"],
  ["STITHY_OUTPUT", "a file for what it passes on"],
];

/** Which agent a step or trigger is about, by the role its "Start an agent" step gave it. */
function RoleField({ value, onChange, trigger }: { value?: string | null; onChange: (role: string | undefined) => void; trigger?: boolean }) {
  return (
    <Field
      label={trigger ? "Only for the agent with role" : "For the agent with role"}
      htmlFor="node-role"
      hint={trigger ? "Empty: any agent of the task." : "Empty: the task's newest agent."}
    >
      <Input
        id="node-role"
        value={value ?? ""}
        placeholder="e.g. builder or reviewer"
        onChange={(e) => onChange(e.target.value.trim() || undefined)}
        className="font-mono"
      />
    </Field>
  );
}

/** A state's stages: steps of the work inside its column, in order. */
function StagesEditor({ stages, onChange }: { stages: WorkflowStage[]; onChange: (stages: WorkflowStage[]) => void }) {
  // The stage just added: its name takes the focus, selected, to be typed over.
  const [added, setAdded] = useState<string | null>(null);

  const move = (i: number, d: -1 | 1) => {
    const next = [...stages];
    [next[i], next[i + d]] = [next[i + d]!, next[i]!];
    onChange(next);
  };

  const icon = "flex size-8 shrink-0 items-center justify-center rounded-md text-subtle hover:bg-surface-2 disabled:opacity-30";

  return (
    <fieldset className="flex flex-col gap-2 rounded-lg border border-line p-3">
      <legend className="px-1 text-[12.5px] font-medium text-fg-2">Stages</legend>
      {stages.map((st, i) => (
        <div key={st.id} className="flex items-center gap-1">
          <Input
            aria-label={`Stage ${i + 1}`}
            value={st.name}
            autoFocus={st.id === added}
            onFocus={(e) => st.id === added && e.currentTarget.select()}
            onChange={(e) => onChange(stages.map((x) => (x.id === st.id ? { ...x, name: e.target.value } : x)))}
            className="min-w-0 flex-1"
          />
          <button type="button" aria-label={`Move ${st.name} earlier`} disabled={i === 0} onClick={() => move(i, -1)} className={icon}>
            <ArrowUp size={14} aria-hidden="true" />
          </button>
          <button type="button" aria-label={`Move ${st.name} later`} disabled={i === stages.length - 1} onClick={() => move(i, 1)} className={icon}>
            <ArrowDown size={14} aria-hidden="true" />
          </button>
          <button type="button" aria-label={`Remove ${st.name}`} onClick={() => onChange(stages.filter((x) => x.id !== st.id))} className={`${icon} hover:text-danger`}>
            <Trash2 size={14} aria-hidden="true" />
          </button>
        </div>
      ))}
      <Button
        variant="ghost"
        className="self-start"
        onClick={() => {
          const id = uniqueId(
            "stage",
            stages.map((s) => s.id),
          );

          setAdded(id);
          onChange([...stages, { id, name: "New stage" }]);
        }}
      >
        <Plus size={14} aria-hidden="true" /> Add a stage
      </Button>
      <p className="text-[12px] text-subtle">
        Steps of the work inside this column, e.g. “Committing” and “Check commits”. The board and the task page name a task's stage; a task entering
        the state starts in the first. Triggers and buttons can be limited to stages.
      </p>
    </fieldset>
  );
}

/** For a trigger in a state with stages: which stages it applies in. */
function StageFilter({ wf, node, onChange }: { wf: Workflow; node: FlowNode; onChange: (stages: string[] | undefined) => void }) {
  const stages = wf.states.find((s) => s.id === node.state)?.stages ?? [];
  const chosen = node.stages ?? [];

  return (
    <fieldset className="flex flex-col gap-2 rounded-lg border border-line p-3">
      <legend className="px-1 text-[12.5px] font-medium text-fg-2">
        {node.type === "entered" ? "When the task arrives in the stage" : "Only in the stages"}
      </legend>
      {stages.map((st) => (
        <Check
          key={st.id}
          checked={chosen.includes(st.id)}
          onChange={(on) => {
            const next = on ? [...chosen, st.id] : chosen.filter((x) => x !== st.id);
            const ordered = stages.map((x) => x.id).filter((x) => next.includes(x));
            onChange(ordered.length ? ordered : undefined);
          }}
        >
          {st.name}
        </Check>
      ))}
      <p className="text-[12px] text-subtle">
        {node.type === "entered"
          ? "Nothing ticked: it runs when the task enters the state. Ticked: when it arrives in one of these stages, also from another stage."
          : node.type === "button"
            ? "Nothing ticked: the button shows in every stage."
            : "Nothing ticked: it fires in every stage."}
      </p>
    </fieldset>
  );
}

const waitUnits = [
  { unit: "minutes", label: "minutes", size: 1 },
  { unit: "hours", label: "hours", size: 60 },
  { unit: "days", label: "days", size: 1440 },
] as const;

/** "Waiting longer than": a number and a unit, kept as minutes. */
/** The status to set, with the ones the project's tickets have as suggestions. */
function TicketStatusField({ status, onChange }: { status: string; onChange: (status: string) => void }) {
  const { projectId } = useParams({ strict: false });
  const imports = useQuery({ ...importsQuery(projectId ?? ""), enabled: !!projectId }).data;
  const sources = imports?.sources ?? [];
  const board = useQuery({ ...boardQuery(projectId ?? ""), enabled: !!projectId }).data;
  const issues = sources.filter((s) => s.options.issues);
  // A forge's issues are open or closed: the states its trackers filter by (all of them aside).
  const filtered = issues.flatMap((s) => imports?.trackers.find((t) => t.id === s.tracker)?.filters.find((f) => f.key === "state")?.choices ?? []);
  const seen = new Set<string>(filtered.flatMap((c) => (c.value === "all" ? [] : [c.value])));

  for (const task of board?.tasks ?? []) for (const link of task.links) if (link.kind === "ticket" && link.state) seen.add(link.state);

  return (
    <>
      <Field
        label="Status"
        htmlFor="node-ticket-status"
        hint="The status's name as the tracker shows it, e.g. Open or In Progress. Jira gets there by one of its transitions; GitHub and GitLab issues are open or closed."
      >
        <Input id="node-ticket-status" list="node-ticket-statuses" value={status} onChange={(e) => onChange(e.target.value)} />
        <datalist id="node-ticket-statuses">
          {[...seen].sort().map((s) => (
            <option key={s} value={s} />
          ))}
        </datalist>
      </Field>
      <p className="text-[12px] text-subtle">
        Tasks that weren't imported from a tracker, and issues that have the status already, are left as they are. If the tracker can't get there
        from the issue's status, the step fails and says which statuses it can go to.
      </p>
      {projectId && issues.length === 0 && (
        <p className="text-[12px] text-waiting">This project has no tracker connected yet; add one in the project's settings under Connections.</p>
      )}
    </>
  );
}

function WaitField({ minutes, state, onChange }: { minutes: number; state: string; onChange: (minutes: number) => void }) {
  const unit = [...waitUnits].reverse().find((u) => minutes % u.size === 0) ?? waitUnits[0];
  const [count, setCount] = useState(String(minutes / unit.size));
  const [size, setSize] = useState<number>(unit.size);

  // Another node picked; not what's being typed (kept as 0 while it's wrong).
  useEffect(() => {
    if (minutes === 0 || Number(count) * size === minutes) return;

    setCount(String(minutes / unit.size));
    setSize(unit.size);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [minutes]);

  const commit = (c: string, s: number) => {
    setCount(c);
    setSize(s);
    const n = Number(c);

    // Anything else is kept as 0, which the workflow's check refuses.
    onChange(Number.isInteger(n) && n > 0 ? n * s : 0);
  };

  const total = Number(count) * size;
  const wrong = !Number.isInteger(Number(count)) || total < 1 || total > 30 * 1440;

  return (
    <>
      <div className="flex gap-2">
        <Field label="Longer than" htmlFor="node-wait">
          <Input
            id="node-wait"
            type="number"
            min={1}
            value={count}
            onChange={(e) => commit(e.target.value, size)}
            aria-invalid={wrong}
            aria-describedby={wrong ? "node-wait-error" : undefined}
            className="w-24"
          />
        </Field>
        <Field label="Unit" htmlFor="node-wait-unit">
          <Select id="node-wait-unit" value={String(size)} onChange={(e) => commit(count, Number(e.target.value))}>
            {waitUnits.map((u) => (
              <option key={u.unit} value={String(u.size)}>
                {u.label}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      {wrong && (
        <p id="node-wait-error" className="text-[12px] text-danger">
          A whole number, from 1 minute to 30 days.
        </p>
      )}
      <p className="text-[12px] text-subtle">
        Runs once when a task has been in {state} that long, again only after it leaves and comes back. Limited to stages, it counts from the
        stage's arrival.
      </p>
    </>
  );
}

/** A gate's "When it can't tell": refuse the move (the default), or let the task through. */
function LetThrough({ on, onChange, what }: { on: boolean; onChange: (on: boolean) => void; what: string }) {
  return (
    <fieldset className="flex flex-col gap-1.5 rounded-lg border border-line p-3">
      <legend className="px-1 text-[12.5px] text-muted">When it can't tell ({what})</legend>
      <label className="flex items-center gap-2 text-[13px] text-fg-2">
        <input type="radio" name="gate-unsure" checked={!on} onChange={() => onChange(false)} /> Refuse the move
      </label>
      <label className="flex items-center gap-2 text-[13px] text-fg-2">
        <input type="radio" name="gate-unsure" checked={on} onChange={() => onChange(true)} /> Let it through
      </label>
    </fieldset>
  );
}

/** What a gate guards, in words. */
function GateNote({ wf, state }: { wf: Workflow; state: string }) {
  return (
    <p className="text-[12px] text-subtle">
      Every move into {stateName(wf, state)} asks it: buttons, Move to, the bulk bar, chains and the API. Moves back to an earlier state skip gates; a project owner may move a
      task anyway, noted on its timeline.
    </p>
  );
}

/** The plugin tools a step's agent gets: its library agent's, but what the step leaves out. */
function StepTools({ agent, value, onChange }: { agent?: string | null; value: string[]; onChange: (value: string[]) => void }) {
  const { projectId } = useParams({ strict: false });
  const spec = useLibraryAgents(projectId).find((a) => a.name === agent);

  return (
    <PluginTools
      projectId={projectId}
      value={value}
      inherited={spec?.leave_out ?? []}
      onChange={onChange}
      intro={spec ? `As ${spec.name} gets them; leave out more for this step.` : "The agent gets those that are ticked."}
    />
  );
}
