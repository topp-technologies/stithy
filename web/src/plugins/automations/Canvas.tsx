import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import {
  Background,
  BackgroundVariant,
  BaseEdge,
  Controls,
  Panel,
  EdgeLabelRenderer,
  Handle,
  Position,
  ReactFlow,
  ReactFlowProvider,
  applyNodeChanges,
  getBezierPath,
  useReactFlow,
  useStore,
  type Connection,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeChange,
  type NodeProps,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import clsx from "clsx";
import { goTo } from "./nav";
import { AlertTriangle, Plus } from "lucide-react";

import type { FlowEdge, Flow, FlowNode, FlowOutcome, HarnessId } from "../../api";
import {
  NODE_H,
  NODE_W,
  addConnected,
  addNode,
  connect,
  isTrigger,
  kindLabel,
  nodeRef,
  nodeTitle,
  outcomeLabel,
  outcomesOf,
  removeNodes,
  disconnect,
  stack,
  tidy,
} from "./flow";
import { actionKinds, isActionKind, isProjectTriggerKind, newAction, newTrigger, nodeLine, triggerKinds, type ActionKind } from "./Fields";
import { pluginOf } from "../../plugins";
import { isTriggerKind } from "../../flowKinds";
import type { ProjectTrigger } from "../../flowKinds";
import { edgeLabelAt, edgeWord, handleClass, handleLook, handleTop, intoKey, outcomeTone } from "../../flowOutcome";
import { groupTone } from "../../components/flow/Inspector";
import { kindIcon } from "../../flowIcons";
import { AddMenu as SharedAddMenu, spotOf, type AddGroup, type AddItem, type MenuSpot } from "../../components/flow/AddMenu";

// An automation's flow on a canvas, in the workflow editor's look: triggers
// at the left, steps wired to them, each step's outcomes a handle of its own.

export type FlowSelection = { kind: "node"; id: string } | { kind: "edge"; edge: FlowEdge } | null;




interface Ctx {
  readOnly: boolean;
  names?: Map<string, string>;
  unreached: Set<string>;
  wired: Set<string>;
  openAdd: (e: ReactMouseEvent, after: { from: string; on: FlowOutcome }) => void;
}

const CanvasContext = createContext<Ctx | null>(null);

const useCanvas = () => useContext(CanvasContext)!;

type FlowNodeData = { node: FlowNode };

type CanvasNode = Node<FlowNodeData, "auto">;

function NodeView({ data, selected }: NodeProps<CanvasNode>) {
  const { readOnly, unreached, wired, openAdd, names } = useCanvas();
  const n = data.node;
  const trigger = isTrigger(n);
  const Icon = kindIcon(n.type);
  const outs = outcomesOf(n);
  const loose = unreached.has(n.id);
  const title = nodeTitle(n);
  const line = nodeLine(n, names);

  return (
    <div
      style={{ width: NODE_W, height: NODE_H }}
      className={clsx(
        "group relative flex items-center gap-2.5 border bg-panel px-2.5 shadow-[0_1px_0_rgba(0,0,0,.4)]",
        // Room for the outcomes' labels at the right edge.
        outs.length > 1 ? "pr-[4.5rem]" : "pr-6",
        trigger ? "rounded-l-[30px] rounded-r-xl pl-2" : "rounded-xl",
        selected ? "border-accent ring-2 ring-accent/30" : loose ? "border-waiting/50" : "border-line-strong hover:border-[#3a332a]",
      )}
      data-node={n.id}
    >
      {!trigger && <Handle type="target" position={Position.Left} className={handleClass} style={handleLook(outcomeTone("done"), wired.has(intoKey(n.id)))} />}
      <span className={clsx("flex size-10 shrink-0 items-center justify-center", trigger ? "rounded-full" : "rounded-lg", groupTone[trigger ? "trigger" : "action"])}>
        <Icon size={18} aria-hidden="true" />
      </span>
      <span className="flex min-w-0 flex-col">
        <span className="truncate text-[12.5px] leading-tight font-medium text-fg" title={title}>
          {title}
        </span>
        <span className="line-clamp-2 text-[11.5px] leading-snug break-words text-subtle" title={line}>
          {line}
        </span>
      </span>
      {loose && (
        <span
          title="No trigger leads here, so this never runs"
          className="absolute -top-2 right-2 flex items-center gap-1 rounded-full bg-waiting-soft px-1.5 text-[10.5px] text-waiting"
        >
          <AlertTriangle size={10} aria-hidden="true" /> not connected
        </span>
      )}
      {outs.map((on, i) => {
        const top = handleTop(outs.length, i);
        const label = outcomeLabel(on);

        return (
          <div key={on}>
            <Handle type="source" id={on} position={Position.Right} style={{ top, ...handleLook(outcomeTone(on), wired.has(`${n.id}|${on}`)) }} className={handleClass} title={label} />
            {outs.length > 1 && (
              <span className="pointer-events-none absolute right-2 -translate-y-1/2 text-[10.5px] text-subtle" style={{ top }}>
                {label}
              </span>
            )}
            {!readOnly && !wired.has(`${n.id}|${on}`) && (
              <button
                type="button"
                aria-label={`Add a step after ${nodeRef(n)}${outs.length > 1 ? `, ${label.toLowerCase()}` : ""}`}
                title={outs.length > 1 ? `Add a step: ${label.toLowerCase()}` : "Add the next step"}
                onClick={(e) => openAdd(e, { from: n.id, on })}
                style={{ top }}
                className={clsx(
                  "nodrag absolute -right-11 flex size-6 -translate-y-1/2 items-center justify-center rounded-md border border-line-strong bg-surface text-subtle hover:border-accent hover:text-fg",
                  "opacity-60 group-hover:opacity-100 max-sm:opacity-100",
                  // Taller than the handles are apart (44px on a phone): every other outcome's button steps aside.
                  i % 2 === 1 && "!-right-[4.75rem]",
                )}
              >
                <Plus size={13} aria-hidden="true" />
              </button>
            )}
          </div>
        );
      })}
    </div>
  );
}

type OutcomeEdgeData = { on: FlowOutcome };

/** A connection, coloured and labelled by the outcome it goes on by. */
function OutcomeEdge({ id, sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, selected, data, markerEnd }: EdgeProps<Edge<OutcomeEdgeData>>) {
  // A line back to an earlier step (a loop) goes around below the nodes, not behind them.
  const loop = targetX < sourceX + 20;
  const [path] = loop ? loopPath(sourceX, sourceY, targetX, targetY) : getBezierPath({ sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition });
  const on = data?.on ?? "done";

  return (
    <>
      <BaseEdge id={id} path={path} markerEnd={markerEnd} interactionWidth={24} style={{ stroke: outcomeTone(on), strokeWidth: selected ? 3.5 : 1.5, filter: selected ? `drop-shadow(0 0 3px ${outcomeTone(on)})` : undefined }} />
      {/* A loop's pill sits on its way back, below, where it can't be taken for another line's. */}
      {(on !== "done" || loop) && (
        <EdgeLabelRenderer>
          <span
            style={{ ...(loop ? loopLabelAt(sourceX, sourceY, targetX, targetY) : edgeLabelAt(sourceX, sourceY)), color: outcomeTone(on), borderColor: outcomeTone(on) }}
            className="pointer-events-none absolute rounded-full border bg-panel px-1.5 text-[10px] leading-4"
          >
            {edgeWord(on)}
          </span>
        </EdgeLabelRenderer>
      )}
    </>
  );
}

const refOf = (flow: Flow, id: string) => {
  const n = flow.nodes.find((x) => x.id === id);

  return n ? nodeRef(n) : id;
};

/** Right out of the circle, down below both nodes, back left, up and into the step. */
function loopPath(sx: number, sy: number, tx: number, ty: number): [string] {
  const r = 16;
  const below = loopBelow(sy, ty);

  // Up into the step from below, close to it, so it reads as its own line, not a fork of one from the left.
  return [`M ${sx} ${sy} H ${sx + r} V ${below} H ${tx - 8} V ${ty} H ${tx}`];
}

const loopBelow = (sy: number, ty: number) => Math.max(sy, ty) + NODE_H / 2 + 28;

/** The middle of a loop's way back. */
function loopLabelAt(sx: number, sy: number, tx: number, ty: number): React.CSSProperties {
  return { transform: `translate(-50%, -50%) translate(${(sx + tx) / 2}px, ${loopBelow(sy, ty)}px)` };
}

const nodeTypes = { auto: NodeView };

const edgeTypes = { outcome: OutcomeEdge };

interface AddMenuState extends MenuSpot {
  after?: { from: string; on: FlowOutcome };
  /** Only triggers, or only steps. */
  only?: "trigger" | "step";
}

/** A kind an automation can add. */
export type ProjectKind = ProjectTrigger["type"] | ActionKind;

/** A kind as an item of the add menu. */
export const kindItem = (k: FlowNode["type"] | ActionKind): AddItem => ({
  value: k,
  label: kindLabel(k),
  from: pluginOf(k),
  icon: kindIcon(k),
  tone: groupTone[isTriggerKind(k) ? "trigger" : "action"],
  round: isTriggerKind(k),
});

/** What the add menu offers: triggers ("When") and steps, headed by the outcome they follow. */
export function addGroups(flow: Flow, menu: { after?: { on: FlowOutcome }; only?: "trigger" | "step" }): AddGroup[] {
  // One webhook per automation: its address.
  const hasWebhook = flow.nodes.some((n) => n.type === "webhook");

  return [
    ...(menu.after || menu.only === "step" ? [] : [{ title: "When", items: triggerKinds().map((k) => (hasWebhook && k === "webhook" ? { ...kindItem(k), disabled: "It has one already: one address each" } : kindItem(k))) }]),
    ...(menu.only === "trigger" ? [] : [{ title: menu.after ? outcomeLabel(menu.after.on) : "Do", items: actionKinds().map(kindItem) }]),
  ];
}

/** Picks the kind of trigger or step to add. */
export function AddMenu({ menu, onPick, onClose, flow }: { menu: AddMenuState; onPick: (kind: ProjectKind) => void; onClose: () => void; flow: Flow }) {
  return (
    <SharedAddMenu
      at={menu}
      groups={addGroups(flow, menu)}
      onPick={(v) => {
        if (isProjectTriggerKind(v) || isActionKind(v)) onPick(v);
      }}
      onClose={onClose}
      more={{ label: "More steps from plugins…", detail: "Steps come from plugins", onPick: () => goTo("/marketplace/automation") }}
    />
  );
}

/** Opens the add menu below (or above) the element clicked. */
export function menuAt(e: ReactMouseEvent, rest: Omit<AddMenuState, "x" | "y" | "above">): AddMenuState {
  return { ...spotOf(e), ...rest };
}

/** Adds the kind picked from the menu to the flow. */
export function addPicked(flow: Flow, kind: ProjectKind, harness: HarnessId, after?: { from: string; on: FlowOutcome }) {
  if (isProjectTriggerKind(kind)) return addConnected(flow, newTrigger(kind));

  return after ? addNode(flow, newAction(kind, harness), after) : addConnected(flow, newAction(kind, harness));
}

interface CanvasProps {
  flow: Flow;
  onChange: (flow: Flow) => void;
  selection: FlowSelection;
  onSelect: (s: FlowSelection) => void;
  unreached: Set<string>;
  harness: HarnessId;
  readOnly: boolean;
  /** Every node placed by the layout (dragging is off), else where it was put. */
  auto: boolean;
  /** A phone's canvas: one node a row, in the order a run reaches them (placed, as with `auto`). */
  stacked?: boolean;
  /** The project's automations by id, for a trigger that names one. */
  names?: Map<string, string>;
}

export function AutomationCanvas(props: CanvasProps) {
  return (
    <ReactFlowProvider>
      <Canvas {...props} />
    </ReactFlowProvider>
  );
}

function Canvas({ flow, onChange, selection, onSelect, unreached, harness, readOnly, auto: arranged, stacked = false, names }: CanvasProps) {
  const [menu, setMenu] = useState<AddMenuState | null>(null);
  const auto = arranged || stacked;
  // What's drawn: the draft, or the draft laid out.
  const shown = useMemo(() => (stacked ? stack(flow) : auto ? tidy(flow) : flow), [flow, auto, stacked]);

  const derived = useMemo<CanvasNode[]>(
    () =>
      shown.nodes.map((n) => ({
        id: n.id,
        type: "auto",
        ariaLabel: nodeRef(n),
        position: { x: n.x, y: n.y },
        data: { node: n },
        selected: selection?.kind === "node" && selection.id === n.id,
      })),
    [shown.nodes, selection],
  );

  const [nodes, setNodes] = useState(derived);
  useEffect(() => setNodes(derived), [derived]);
  // Said for a moment, e.g. why a dragged node went back.
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 3500);

    return () => clearTimeout(t);
  }, [notice]);


  const edges = useMemo<Edge<OutcomeEdgeData>[]>(
    () =>
      flow.edges.map((e) => ({
        id: `${e.from}|${e.on}|${e.to}`,
        source: e.from,
        sourceHandle: e.on,
        target: e.to,
        type: "outcome",
        data: { on: e.on },
        // Named by what it joins, not by ids.
        ariaLabel: `${refOf(flow, e.from)}, ${outcomeLabel(e.on).toLowerCase()}, → ${refOf(flow, e.to)}`,
        selected: selection?.kind === "edge" && selection.edge.from === e.from && selection.edge.to === e.to && selection.edge.on === e.on,
      })),
    [flow, selection],
  );

  // Each outcome and each node's way in that something is connected to.
  const wired = useMemo(() => new Set(flow.edges.flatMap((e) => [`${e.from}|${e.on}`, intoKey(e.to)])), [flow.edges]);

  const ctx = useMemo<Ctx>(
    () => ({
      readOnly,
      names,
      unreached,
      wired,
      openAdd: (e, after) => {
        e.stopPropagation();
        setMenu(menuAt(e, { after }));
      },
    }),
    [readOnly, unreached, wired, names],
  );

  const onNodesChange = useCallback((changes: NodeChange<CanvasNode>[]) => setNodes((ns) => applyNodeChanges(changes, ns)), []);

  const edgeOf = (e: Edge): FlowEdge | null => {
    const on = e.sourceHandle;

    return on === "done" || on === "failed" || on === "yes" || on === "no" ? { from: e.source, to: e.target, on } : null;
  };

  const isValidConnection = useCallback(
    (c: Connection | Edge) => {
      const to = flow.nodes.find((n) => n.id === c.target);

      return !!c.source && !!to && !isTrigger(to);
    },
    [flow.nodes],
  );

  const pick = (kind: ProjectKind) => {
    if (!menu) return;

    const added = addPicked(flow, kind, harness, menu.after);
    onChange(added.flow);
    onSelect({ kind: "node", id: added.id });
    setMenu(null);
  };

  const snap = (v: number) => Math.round(v / 10) * 10;

  return (
    <CanvasContext.Provider value={ctx}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        colorMode="dark"
        onNodesChange={onNodesChange}
        nodesDraggable={!readOnly}
        nodesConnectable={!readOnly}
        onNodeDragStop={(_, dragged) => {
          // Arranged automatically, the layout places it: it goes back, saying how to place it by hand.
          if (auto) {
            setNodes(derived);
            setNotice("Arranged automatically: turn Arrange automatically off to place nodes by hand.");

            return;
          }

          onChange({ ...flow, nodes: flow.nodes.map((n) => (n.id === dragged.id ? { ...n, x: snap(dragged.position.x), y: snap(dragged.position.y) } : n)) });
        }}
        onConnect={(c) => {
          const on = c.sourceHandle;

          if (c.source && c.target && (on === "done" || on === "failed" || on === "yes" || on === "no")) onChange(connect(flow, { from: c.source, to: c.target, on }));
        }}
        isValidConnection={isValidConnection}
        onNodeClick={(_, n) => onSelect({ kind: "node", id: n.id })}
        // Enter or Space on a focused node opens it, as a click does.
        onKeyDown={(e) => {
          const id = e.target instanceof HTMLElement && e.target.classList.contains("react-flow__node") ? e.target.dataset.id : undefined;

          if (id && (e.key === "Enter" || e.key === " ")) onSelect({ kind: "node", id });
        }}
        onEdgeClick={(_, e) => {
          const edge = edgeOf(e);

          if (edge) onSelect({ kind: "edge", edge });
        }}
        onPaneClick={() => onSelect(null)}
        onDelete={({ nodes: ns, edges: es }) => {
          if (readOnly) return;

          let next = removeNodes(
            flow,
            ns.map((n) => n.id),
          );

          for (const e of es) {
            const edge = edgeOf(e);

            if (edge) next = disconnect(next, edge);
          }

          onChange(next);
          onSelect(null);
        }}
        deleteKeyCode={readOnly ? null : ["Backspace", "Delete"]}
        fitView
        fitViewOptions={FIT}
        panOnScroll
        zoomOnPinch
        minZoom={0.25}
        maxZoom={1.5}
        proOptions={{ hideAttribution: true }}
        connectionRadius={28}
      >
        <Background variant={BackgroundVariant.Dots} gap={20} size={1} color="#3a332a" />
        <Controls showInteractive={false} position="bottom-right" fitViewOptions={FIT} />
        <FollowSelection selection={selection} />
        <FitOnResize selected={selection?.kind === "node"} />
        <FitOnTidy flow={shown} />
        {notice && (
          <Panel position="top-center" className="pointer-events-none">
            <p role="status" className="w-max max-w-[90vw] rounded-lg border border-line-strong bg-panel px-3 py-2 text-[12.5px] text-fg-2 shadow-xl">
              {notice}
            </p>
          </Panel>
        )}
        {!readOnly && flow.nodes.length === 0 && (
          <Panel position="top-center" className="mt-20 flex max-w-[90vw] flex-col items-center gap-2 text-center">
            <p className="text-[13px] text-muted">What starts it: a schedule, a webhook, a push, CI, the tracker, another automation, or someone by hand.</p>
            <button type="button" onClick={(e) => setMenu(menuAt(e, { only: "trigger" }))} className="flex min-h-9 items-center gap-1.5 rounded-md bg-accent px-3 text-[13px] font-medium text-[#1a1208] hover:brightness-110">
              <Plus size={15} aria-hidden="true" /> Add a trigger
            </button>
          </Panel>
        )}
        {!readOnly && flow.nodes.length > 0 && (
          <Panel position="top-left" className="flex gap-1.5">
            <button type="button" onClick={(e) => setMenu(menuAt(e, { only: "trigger" }))} className="flex min-h-8 items-center gap-1 rounded-md border border-line bg-panel px-2.5 text-[12.5px] text-fg-2 hover:bg-surface-2">
              <Plus size={14} aria-hidden="true" /> Add a trigger
            </button>
            <button type="button" onClick={(e) => setMenu(menuAt(e, { only: "step" }))} className="flex min-h-8 items-center gap-1 rounded-md border border-line bg-panel px-2.5 text-[12.5px] text-fg-2 hover:bg-surface-2">
              <Plus size={14} aria-hidden="true" /> Add a step
            </button>
          </Panel>
        )}
      </ReactFlow>
      {menu && <AddMenu menu={menu} flow={flow} onPick={pick} onClose={() => setMenu(null)} />}
    </CanvasContext.Provider>
  );
}

/** The buttons at the top left (Add a trigger, Add a step): a fitted flow stays below them, or a phone can't tap its first step. */
const TOOLBAR = 56;

/** Fitting the whole flow stops at a readable size: past it, the canvas pans. */
const FIT = { minZoom: 0.75, maxZoom: 1, padding: { top: `${TOOLBAR}px`, bottom: 0.2, x: 0.2 } } as const;

/**
 * Brings a selected node into sight, e.g. one just added to the right of the
 * last, which would land under the inspector that opens for it.
 */
function FollowSelection({ selection }: { selection: FlowSelection }) {
  const rf = useReactFlow();
  const width = useStore((s) => s.width);
  const height = useStore((s) => s.height);
  const id = selection?.kind === "node" ? selection.id : null;
  useEffect(() => {
    if (!id || !width || !height) return;

    // Once the inspector has opened and the canvas has its new size.
    const t = setTimeout(() => {
      const node = rf.getInternalNode(id);

      if (!node) return;
      const { x, y } = node.internals.positionAbsolute;
      const { x: vx, y: vy, zoom } = rf.getViewport();
      const left = x * zoom + vx;
      const top = y * zoom + vy;
      // With room for its "+" buttons on the right; moved only as far as it takes, so the rest stays in sight.
      const right = left + (NODE_W + 48) * zoom;
      const bottom = top + NODE_H * zoom;
      const dx = left < 16 ? 16 - left : right > width - 16 ? width - 16 - right : 0;
      const dy = top < TOOLBAR ? TOOLBAR - top : bottom > height - 16 ? height - 16 - bottom : 0;

      if (!dx && !dy) return;

      // Smaller first, as far as stays readable, so the start stays in sight too; only then panned.
      const all = rf.getNodesBounds(rf.getNodes());
      const fits = Math.min((width - 64) / (all.width + 48), (height - 32 - TOOLBAR) / all.height);

      if (fits >= 0.8) void rf.fitView({ padding: { top: `${TOOLBAR}px`, bottom: 0.15, x: 0.15 }, minZoom: 0.8, maxZoom: Math.min(zoom, 1), duration: 300 });
      else void rf.setViewport({ x: vx + dx, y: vy + dy, zoom }, { duration: 300 });
    }, 80);

    return () => clearTimeout(t);
  }, [id, rf, width, height]);

  return null;
}

/**
 * Fits the view again when the canvas got shorter or taller (a run's panel
 * above it opened or closed), unless a node is selected: that one is followed.
 */
function FitOnResize({ selected }: { selected: boolean }) {
  const rf = useReactFlow();
  const height = useStore((s) => s.height);
  const last = useRef(height);

  useEffect(() => {
    const before = last.current;
    last.current = height;

    if (!before || !height || selected || Math.abs(before - height) < 40) return;
    const t = setTimeout(() => void rf.fitView({ ...FIT, duration: 300 }), 50);

    return () => clearTimeout(t);
  }, [height, selected, rf]);

  return null;
}

/** Fits the view again when every node moved at once (Tidy up), at a readable size. */
function FitOnTidy({ flow }: { flow: Flow }) {
  const rf = useReactFlow();
  const last = useRef<Map<string, string>>(new Map());
  useEffect(() => {
    const now = new Map(flow.nodes.map((n) => [n.id, `${n.x},${n.y}`]));
    const before = last.current;
    last.current = now;
    const moved = flow.nodes.filter((n) => before.has(n.id) && before.get(n.id) !== now.get(n.id)).length;

    if (moved > 1) setTimeout(() => void rf.fitView({ ...FIT, duration: 300 }), 30);
  }, [flow.nodes, rf]);

  return null;
}

export type { AddMenuState };
