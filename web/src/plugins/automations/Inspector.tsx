import type { Flow, FlowNode, HarnessId } from "../../api";
import type { AutomationSaved } from "./types";
import {
  actionOf,
  connect,
  disconnect,
  isStep,
  isTrigger,
  kindLabel,
  nodeRef,
  nodeTitle,
  outcomesOf,
  removeNodes,
  replaceKind,
  stepsOf,
  targetsOf,
  triggerOf,
  updateNode,
} from "./flow";
import { addGroups, addPicked, kindItem, type FlowSelection } from "./Canvas";
import { ActionFields, TriggerFields, actionKinds, isActionKind, isProjectTriggerKind, newAction, newTrigger, triggerKinds } from "./Fields";
import { PluginNodeFields } from "../../components/flow/SchemaForm";
import { isPluginKind, pluginOf } from "../../plugins";
import { kindIcon } from "../../flowIcons";
import { ConnectionPanel, DeleteButton, GoesOnTo, InspectorPanel, groupTone } from "../../components/flow/Inspector";
import { Field, Input, Select } from "../../components/ui";

// The settings of what is selected in an automation's flow: a trigger's or a
// step's fields and where it goes on to, or a connection.

interface Props {
  projectId: string;
  automationId?: string;
  flow: Flow;
  onChange: (flow: Flow) => void;
  selection: NonNullable<FlowSelection>;
  onSelect: (s: FlowSelection) => void;
  examples: Record<string, string>;
  harness: HarnessId;
  readOnly: boolean;
  runsAs: string | null;
  whom: string;
  onToken: (saved: AutomationSaved) => void;
}

export function AutomationInspector(props: Props) {
  const { flow, selection, onSelect, onChange, readOnly } = props;

  if (selection.kind === "edge") {
    const { edge } = selection;

    const ref = (id: string) => {
      const n = flow.nodes.find((x) => x.id === id);

      return n ? nodeRef(n) : id;
    };

    return (
      <ConnectionPanel
        from={ref(edge.from)}
        to={ref(edge.to)}
        on={edge.on}
        readOnly={readOnly}
        onClose={() => onSelect(null)}
        onRemove={() => {
          onChange(disconnect(flow, edge));
          onSelect(null);
        }}
      />
    );
  }

  const node = flow.nodes.find((n) => n.id === selection.id);

  if (!node) return null;

  return <NodePanel {...props} node={node} />;
}

function NodePanel({ projectId, automationId, flow, onChange, onSelect, examples, harness, readOnly, runsAs, whom, onToken, node }: Props & { node: FlowNode }) {
  const trigger = isTrigger(node);
  const set = (change: (n: FlowNode) => FlowNode) => onChange(updateNode(flow, node.id, change));
  const example = examples[node.id];
  const steps = stepsOf(flow);

  return (
    <InspectorPanel title={nodeTitle(node)} icon={kindIcon(node.type)} tone={groupTone[trigger ? "trigger" : "action"]} round={trigger} onClose={() => onSelect(null)}>
      <fieldset disabled={readOnly} className="contents">
        <Field label="Type" htmlFor="node-kind">
          <Select
            id="node-kind"
            value={node.type}
            onChange={(e) => {
              const kind = e.target.value;

              if (trigger && isProjectTriggerKind(kind)) onChange(replaceKind(flow, node.id, newTrigger(kind)));
              else if (!trigger && isActionKind(kind)) onChange(replaceKind(flow, node.id, newAction(kind, harness)));
            }}
          >
            {(trigger ? triggerKinds() : actionKinds()).map((k) => (
              <option key={k} value={k}>
                {kindLabel(k)}
                {pluginOf(k) && ` (from ${pluginOf(k)})`}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Name" htmlFor="node-label" hint="Shown on the canvas and in the run's steps.">
          <Input id="node-label" value={node.label ?? ""} placeholder={kindLabel(node.type)} onChange={(e) => set((n) => ({ ...n, label: e.target.value || undefined }))} />
        </Field>
        {isTrigger(node) ? (
          <TriggerFields
            projectId={projectId}
            automationId={automationId}
            trigger={triggerOf(node)}
            onChange={(t) => onChange(replaceKind(flow, node.id, t))}
            onToken={onToken}
          />
        ) : (
          isStep(node) &&
          (isPluginKind(node.type) ? (
            <PluginNodeFields projectId={projectId} node={node} onChange={(next) => onChange(updateNode(flow, node.id, () => next))} />
          ) : (
            <ActionFields projectId={projectId} action={actionOf(node)} runsAs={runsAs} whom={whom} onChange={(a) => onChange(replaceKind(flow, node.id, a))} />
          ))
        )}
        {example && (
          <p className="rounded-md bg-surface-2 px-2.5 py-2 text-[12px] text-fg-2">
            <span className="block text-[11px] text-subtle">As a run now would fill it</span>
            <span className="break-words whitespace-pre-wrap">{example}</span>
          </p>
        )}
      </fieldset>
      <GoesOnTo
        self={node.id}
        outcomes={outcomesOf(node)}
        targets={(on) => targetsOf(flow, node.id, on).map((t) => ({ id: t.id, label: nodeRef(t) }))}
        groups={(on) => {
          const wired = new Set(targetsOf(flow, node.id, on).map((t) => t.id));

          return [
            ...addGroups(flow, { after: { on } }),
            {
              title: "An existing step",
              items: steps
                .filter((s) => !wired.has(s.id))
                .map((s) => ({ ...kindItem(s.type), value: `to:${s.id}`, label: s.id === node.id ? `${nodeRef(s)} (again)` : nodeRef(s) })),
            },
          ];
        }}
        onOpen={(id) => onSelect({ kind: "node", id })}
        onRemove={(on, id) => onChange(disconnect(flow, { from: node.id, to: id, on }))}
        onPick={(on, v) => {
          if (v.startsWith("to:")) return onChange(connect(flow, { from: node.id, to: v.slice(3), on }));

          if (!isActionKind(v)) return;
          const added = addPicked(flow, v, harness, { from: node.id, on });
          onChange(added.flow);
          onSelect({ kind: "node", id: added.id });
        }}
        empty={(on) => (on === "failed" ? "Nothing: a failure here fails the run." : "Nothing: the run ends here.")}
        readOnly={readOnly}
      />
      {!readOnly && (
        <DeleteButton
          onClick={() => {
            onChange(removeNodes(flow, [node.id]));
            onSelect(null);
          }}
        >
          Delete {trigger ? "the trigger" : "the step"}
        </DeleteButton>
      )}
    </InspectorPanel>
  );
}
