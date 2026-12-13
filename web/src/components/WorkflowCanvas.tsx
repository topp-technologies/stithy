import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import {
  Background,
  BackgroundVariant,
  ControlButton,
  Controls,
  Handle,
  Position,
  ReactFlow,
  ReactFlowProvider,
  BaseEdge,
  EdgeLabelRenderer,
  applyNodeChanges,
  getBezierPath,
  useNodesInitialized,
  useReactFlow,
  useStore,
  type Connection,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeChange,
  type NodeProps,
  type OnNodeDrag,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import clsx from "clsx";
import { useNavigate } from "@tanstack/react-router";
import { AlertTriangle, ChevronRight, Flag, Plus, Settings2, Maximize } from "lucide-react";

import type { BlockIssue, FlowOutcome, Workflow, FlowNode } from "../api";
import { AddMenu, type AddGroup, type AddItem } from "./flow/AddMenu";
import { kindIcon } from "../flowIcons";
import { groupTone } from "./flow/Inspector";
import { edgeLabelAt, handleClass, handleId, handleLook, handleOutcome, handleTop, intoKey, outcomeLabel, outcomeTone } from "../flowOutcome";
import {
  ANY_STATE,
  COLUMN,
  NODE_H,
  NODE_W,
  ROW,
  addNode,
  autoLayout,
  canConnect,
  connectProblem,
  connect,
  deleteNodes,
  disconnect,
  insertBetween,
  outcomesOf,
  wayLabel,
  isConnected,
  BAND_HEAD,
  nodeStage,
  runsInStage,
  nodeSummary,
  nodeTitle,
  stageBands,
  stageColor,
  stageName,
  outcomes,
  related,
  setNodeState,
  stateName,
  type StageBand,
  stepKind,
  stepKinds,
  unconnected,
  type StepGroup,
  type NodeKind,
  type StepKind,
} from "../workflowEdit";

/** Lane geometry, in canvas pixels. */
const HEAD = 40;
const PAD = 24;
const GAP = 16;
const MIN_WIDTH = 1100;

export type Selection = { kind: "node"; id: string } | { kind: "lane"; id: string } | { kind: "edge"; from: string; to: string } | null;



interface Lane {
  id: string;
  name: string;
  y: number;
  height: number;
}

interface Layout {
  lanes: Lane[];
  width: number;
}

function layout(wf: Workflow, minWidth: number, bands: Map<string, StageBand[] | null>): Layout {
  const ids = [...wf.states.map((s) => s.id), ANY_STATE];
  let y = 0;

  const lanes = ids.map((id) => {
    const nodes = wf.nodes.filter((n) => n.state === id);
    const bandBottom = Math.max(0, ...(bands.get(id) ?? []).map((b) => b.bottom));
    const bottom = Math.max(bandBottom, nodes.length ? Math.max(...nodes.map((n) => n.y)) + NODE_H : NODE_H);
    const height = HEAD + bottom + PAD;
    const lane = { id, name: stateName(wf, id), y, height };
    y += height + GAP;

    return lane;
  });

  const right = Math.max(0, ...wf.nodes.map((n) => n.x + NODE_W));

  return { lanes, width: Math.max(minWidth, PAD + right + ADD_SPACE + PAD) };
}

/** Room right of the last node for its "+" button. */
const ADD_SPACE = 56;

/** Box width for `columns` nodes in a row. */
const rowWidth = (columns: number) => PAD + columns * COLUMN - (COLUMN - NODE_W) + ADD_SPACE + PAD;

/** How many nodes fit in a row of a canvas this wide: on a phone one (a chain reads downwards), else at least three. */
export function columnsFor(width: number): number {
  if (width < 640) return 1;

  return Math.max(3, Math.floor((width - 32 - rowWidth(0) + (COLUMN - NODE_W)) / COLUMN));
}

interface Ctx {
  wf: Workflow;
  loose: Set<string>;
  /** Issues to check, by node id and, without a node, by state id. */
  checkNodes: Map<string, string[]>;
  checkLanes: Map<string, string[]>;
  /** "node|outcome" of the outcomes that already lead somewhere. */
  wired: Set<string>;
  hoveredEdge: string | null;
  setHoveredEdge: (id: string | null) => void;
  openAdd: (e: ReactMouseEvent<HTMLElement>, target: AddTarget) => void;
  /** The stage whose chains are highlighted, if any. */
  focus: { state: string; stage: string } | null;
  setFocus: (f: { state: string; stage: string } | null) => void;
  select: (s: Selection) => void;
}

const EditorContext = createContext<Ctx | null>(null);

function group(issues: BlockIssue[], key: (i: BlockIssue) => string): Map<string, string[]> {
  const out = new Map<string, string[]>();

  for (const i of issues) out.set(key(i), [...(out.get(key(i)) ?? []), i.text]);

  return out;
}

const useEditor = () => useContext(EditorContext)!;

type LaneNode = Node<{ lane: Lane; width: number; target: boolean }, "lane">;

type StepNode = Node<{ node: FlowNode; related: boolean }, "step">;

type BandNode = Node<{ state: string; band: StageBand; index: number }, "band">;

/** A state: a box holding its nodes. It lights up while a move into it is selected. */
/** The canvas's zoom: touch targets inside it grow as it shrinks. */
const useZoom = () => useStore((s) => s.transform[2]);

// SAFETY: a CSS custom property, which React passes on to the element's style as it is.
const zoomStyle = (zoom: number) => ({ "--zoom": zoom }) as React.CSSProperties;

function LaneView({ data, selected }: NodeProps<LaneNode>) {
  const zoom = useZoom();
  const { wf, openAdd, select, checkLanes } = useEditor();
  const { lane } = data;
  const check = checkLanes.get(lane.id);
  const any = lane.id === ANY_STATE;

  return (
    <div
      className={clsx(
        "h-full w-full rounded-2xl border",
        selected ? "border-accent/70" : data.target ? "border-done/70 ring-2 ring-done/20" : "border-line-strong",
        any ? "border-dashed bg-transparent" : "bg-surface/35",
      )}
    >
      <div className="flex h-10 items-center gap-2 px-4">
        <button
          type="button"
          className="nodrag flex min-w-0 items-center gap-2 rounded-md px-1 py-0.5 text-left hover:bg-surface-2"
          onClick={(e) => {
            e.stopPropagation();

            if (!any) select({ kind: "lane", id: lane.id });
          }}
          title={any ? "Nodes here apply whatever state the task is in" : "State settings"}
        >
          <span className="truncate text-[13px] font-semibold text-fg-2">{lane.name}</span>
          {wf.initial === lane.id && (
            <span className="flex shrink-0 items-center gap-1 rounded-full bg-accent-soft px-2 py-0.5 text-[11px] text-accent">
              <Flag size={10} aria-hidden="true" /> Start
            </span>
          )}
          {any && <span className="text-[12px] text-subtle">applies in every state</span>}
          {check && (
            <span
              title={check.join("\n")}
              data-check
              className="flex shrink-0 items-center gap-1 rounded-full bg-waiting-soft px-2 py-0.5 text-[11px] text-waiting"
            >
              <AlertTriangle size={10} aria-hidden="true" /> check
            </span>
          )}
          {!any && <Settings2 size={13} className="shrink-0 text-subtle" aria-hidden="true" />}
        </button>
        <StageFlow state={lane.id} />
        <button
          type="button"
          className="nodrag relative flex h-7 items-center gap-1 rounded-md px-2 text-[12px] text-subtle before:absolute before:-inset-x-2 before:-inset-y-1.5 hover:bg-surface-2 hover:text-fg pointer-coarse:origin-left pointer-coarse:z-10 pointer-coarse:scale-[clamp(1.3,calc(0.95/var(--zoom,1)),1.6)] pointer-coarse:border pointer-coarse:bg-surface pointer-coarse:border-line-strong pointer-coarse:before:-inset-3"
          onClick={(e) => openAdd(e, { state: lane.id })}
          style={zoomStyle(zoom)}
          aria-label={`Add a trigger to ${lane.name}`}
        >
          <Plus size={13} aria-hidden="true" /> <span className="pointer-coarse:sr-only">Add trigger</span>
        </button>
      </div>
    </div>
  );
}

/** A state's stages in order, in the box's header; one highlights its chains. */
function StageFlow({ state }: { state: string }) {
  const { wf, focus, setFocus } = useEditor();
  const stages = wf.states.find((s) => s.id === state)?.stages ?? [];

  if (!stages.length) return null;

  return (
    <ol aria-label={`Stages of ${stateName(wf, state)}`} className="nodrag flex min-w-0 items-center gap-1 overflow-hidden">
      {stages.map((st, i) => {
        const on = focus?.state === state && focus.stage === st.id;
        const color = stageColor(wf, state, st.id);

        return (
          <li key={st.id} className="flex shrink-0 items-center gap-1">
            {i > 0 && <ChevronRight size={12} className="text-subtle" aria-hidden="true" />}
            <button
              type="button"
              aria-pressed={on}
              title={on ? "Show every stage" : `Highlight what runs in ${st.name}`}
              onClick={(e) => {
                e.stopPropagation();
                setFocus(on ? null : { state, stage: st.id });
              }}
              style={{ borderColor: on ? color : `color-mix(in srgb, ${color} 45%, transparent)`, background: on ? `color-mix(in srgb, ${color} 22%, transparent)` : undefined }}
              className="flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[11.5px] text-fg-2 hover:text-fg"
            >
              <span className="font-mono text-[10.5px]" style={{ color }}>
                {i + 1}
              </span>
              {st.name}
            </button>
          </li>
        );
      })}
    </ol>
  );
}

/** A stage's band in its state's box: a header, and room for the stage's chains. */
function BandView({ data }: NodeProps<BandNode>) {
  const zoom = useZoom();
  const { wf, openAdd, focus } = useEditor();
  const { state, band, index } = data;
  const color = stageColor(wf, state, band.stage);
  const name = stageName(wf, state, band.stage);
  const dim = !!focus && focus.state === state && focus.stage !== band.stage;

  return (
    <div
      role="group"
      aria-label={`Stage ${name}`}
      className={clsx("pointer-events-none h-full w-full rounded-xl border-l-2 transition-opacity", dim && "opacity-40")}
      style={{ borderColor: color, background: `color-mix(in srgb, ${color} 5%, transparent)` }}
    >
      <div className="flex items-center gap-2 px-3" style={{ height: BAND_HEAD }}>
        <span className="font-mono text-[11px] font-semibold" style={{ color }}>
          {index + 1}
        </span>
        <span className="text-[11px] font-semibold tracking-[0.08em] text-fg-2 uppercase">{name}</span>
        <span className="h-px flex-1" style={{ background: `color-mix(in srgb, ${color} 35%, transparent)` }} aria-hidden="true" />
        <button
          type="button"
          className="nodrag pointer-events-auto relative flex h-6 items-center gap-1 rounded-md px-2 text-[11.5px] text-subtle before:absolute before:-inset-x-2 before:-inset-y-1.5 hover:bg-surface-2 hover:text-fg pointer-coarse:origin-right pointer-coarse:z-10 pointer-coarse:scale-[clamp(1.3,calc(1.1/var(--zoom,1)),1.6)] pointer-coarse:border pointer-coarse:bg-surface pointer-coarse:border-line-strong pointer-coarse:before:-inset-3"
          onClick={(e) => openAdd(e, { state, stage: band.stage })}
          style={zoomStyle(zoom)}
          aria-label={`Add a trigger to ${name}`}
        >
          <Plus size={12} aria-hidden="true" /> <span className="pointer-coarse:sr-only">Add trigger</span>
        </button>
      </div>
    </div>
  );
}

/** Steps whose outcome (an agent's, a command's) starts triggers: they get a dashed line to them. */
const agentStep = (n: FlowNode) => n.type === "start_session" || n.type === "send_prompt" || n.type === "run_command";


/** One trigger or step, n8n style: icon, caption, a line about its settings. */
function StepView({ data, selected }: NodeProps<StepNode>) {
  const { wf, loose, wired, openAdd, focus, checkNodes } = useEditor();
  const n = data.node;
  const stage = nodeStage(wf, n);
  const color = stage ? stageColor(wf, n.state, stage) : null;
  // Dimmed when it doesn't run in the highlighted stage; a chain for the whole state runs in each.
  const dim = !!focus && focus.state === n.state && !runsInStage(wf, n, focus.stage);
  const kind = stepKind(n.type);
  const Icon = kindIcon(n.type);
  const trigger = kind.group === "trigger";
  // A gate isn't wired: it guards its state, asked before a task enters.
  const gate = kind.group === "gate";
  // A move ends its chain: only "If it fails" (its gates refused) follows it.
  const last = n.type === "move_to";
  const check = checkNodes.get(n.id);
  const warn = loose.has(n.id) || !!check;
  const outs = outcomesOf(n);
  const title = nodeTitle(wf, n);

  return (
    <div
      style={{ width: NODE_W, height: NODE_H }}
      className={clsx(
        "group relative flex items-center gap-2.5 border bg-panel px-2.5 shadow-[0_1px_0_rgba(0,0,0,.4)]",
        // Room for the outcomes' labels at the right edge.
        outs.length > 1 && "pr-[4.5rem]",
        trigger ? "rounded-l-[30px] rounded-r-xl pl-2" : last ? "rounded-l-xl rounded-r-[30px]" : "rounded-xl",
        selected
          ? "border-accent ring-2 ring-accent/30"
          : data.related
            ? "border-done/70 ring-2 ring-done/20"
            : warn
              ? "border-waiting/50"
              : gate
                ? "border-dashed border-[#6a5a36] bg-[#1a1611]"
                : "border-line-strong hover:border-[#3a332a]",
        dim && "opacity-35",
      )}
      data-related={data.related || undefined}
      data-stage={stage ?? undefined}
    >
      {/* The stage's bar; entry nodes name their stages instead. */}
      {color && !(trigger && n.stages?.length) && (
        <span
          aria-hidden="true"
          className={clsx("absolute inset-y-2 w-[3px] rounded-full", trigger ? "left-[3px]" : "left-0")}
          style={{ background: color }}
        />
      )}
      {trigger && !!n.stages?.length && (
        <span className="absolute -top-2 left-6 flex max-w-[180px] items-center gap-1 overflow-hidden">
          {n.stages.map((id) => (
            <span
              key={id}
              className="truncate rounded-full border bg-panel px-1.5 text-[10px] leading-4"
              style={{ borderColor: stageColor(wf, n.state, id), color: stageColor(wf, n.state, id) }}
            >
              {stageName(wf, n.state, id)}
            </span>
          ))}
        </span>
      )}
      {!trigger && !gate && <Handle type="target" position={Position.Left} className={handleClass} style={handleLook(outcomeTone("done"), wired.has(intoKey(n.id)))} />}
      {/* Where an agent's outcome comes in (dashed, not editable). */}
      {trigger && <Handle type="target" position={Position.Left} id="outcome" isConnectable={false} className="!pointer-events-none !opacity-0" />}
      <span
        className={clsx(
          "flex size-10 shrink-0 items-center justify-center",
          trigger ? "rounded-full" : "rounded-lg",
          groupTone[kind.group],
        )}
      >
        <Icon size={18} aria-hidden="true" />
      </span>
      <span className="flex min-w-0 flex-col">
        {/* Two lines for the title: entries differ by where they come from, at its end. */}
        <span className="line-clamp-2 text-[12.5px] leading-tight font-medium text-fg" title={nodeTitle(wf, n)}>
          {nodeTitle(wf, n)}
        </span>
        <span className="line-clamp-2 text-[11.5px] leading-snug break-words text-subtle" title={nodeSummary(wf, n)}>
          {nodeSummary(wf, n)}
        </span>
      </span>
      {warn && (
        <span
          title={check ? check.join("\n") : "Nothing leads here, so this never runs"}
          data-check={check ? true : undefined}
          className="absolute -top-2 right-2 flex items-center gap-1 rounded-full bg-waiting-soft px-1.5 text-[10.5px] text-waiting"
        >
          <AlertTriangle size={10} aria-hidden="true" /> {check ? "check" : "not connected"}
        </span>
      )}
      {agentStep(n) && (
        <Handle type="source" position={Position.Bottom} id="outcome" isConnectable={false} className="!pointer-events-none !opacity-0" />
      )}
      {/* One handle per way it can end: Then and If it fails, or an If's Yes and No. */}
      {outs.map((on, i) => {
        const top = handleTop(outs.length, i);
        const label = wayLabel(n, on);
        // A move's one way is "If it fails": said, as an If's ways are.
        const named = outs.length > 1 || last;

        return (
          <div key={on}>
            <Handle type="source" id={handleId(on)} position={Position.Right} style={{ top, ...handleLook(outcomeTone(on), wired.has(`${n.id}|${on}`)) }} className={handleClass} title={label} />
            {outs.length > 1 && (
              <span className="pointer-events-none absolute right-2 -translate-y-1/2 text-[10.5px] text-subtle" style={{ top }}>
                {label}
              </span>
            )}
            {!wired.has(`${n.id}|${on}`) && (
              <button
                type="button"
                aria-label={`Add a step after ${title}${named ? `, ${label.toLowerCase()}` : ""}`}
                title={named ? `Add a step: ${label.toLowerCase()}${last ? " (its gates refused)" : ""}` : "Add the next step"}
                onClick={(e) => openAdd(e, { state: n.state, after: n.id, on })}
                style={{ top }}
                className={clsx(
                  "nodrag absolute flex -translate-y-1/2 items-center justify-center rounded-md border border-line-strong bg-surface text-subtle hover:border-accent hover:text-fg",
                  // In the gap to the next column, not over its node.
                  outs.length > 1 ? "-right-8 size-6" : "-right-12 size-7",
                  "opacity-60 group-hover:opacity-100 max-sm:opacity-100",
                  // A phone's touch targets are 44px tall: every other outcome's button steps aside, so they don't overlap.
                  outs.length > 1 && i % 2 === 1 && "max-sm:-right-16",
                )}
              >
                <Plus size={outs.length > 1 ? 13 : 14} aria-hidden="true" />
              </button>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** A connection with a "+" in the middle (on hover or when selected) to add a step in between. */
function ChainEdge({
  id,
  source,
  target,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  selected,
  markerEnd,
  style,
  data,
}: EdgeProps<Edge<{ on: FlowOutcome }>>) {
  const on = data?.on ?? "done";
  const { wf, hoveredEdge, setHoveredEdge, openAdd } = useEditor();

  // A node standing between the two, on the line's way: the line goes around below it, not behind it.
  const below = useStore((st) => {
    let bottom = 0;

    for (const n of st.nodeLookup.values()) {
      if (n.type !== "step" || n.id === source || n.id === target) continue;
      const { x, y } = n.internals.positionAbsolute;
      const h = n.measured.height ?? NODE_H;

      if (x > sourceX && x + (n.measured.width ?? NODE_W) < targetX && y < Math.max(sourceY, targetY) + 4 && y + h > Math.min(sourceY, targetY) - 4) bottom = Math.max(bottom, y + h);
    }

    return bottom;
  });

  const [path, labelX, labelY] =
    targetX < sourceX
      ? wrapPath(sourceX, sourceY, targetX, targetY)
      : below
        ? aroundPath(sourceX, sourceY, targetX, targetY, below + 14)
        : getBezierPath({
          sourceX,
          sourceY,
          targetX,
          targetY,
          sourcePosition,
          targetPosition,
        });

  const shown = selected || hoveredEdge === id;
  const state = wf.nodes.find((n) => n.id === target)?.state ?? "";

  const titleOf = (nodeId: string) => {
    const n = wf.nodes.find((x) => x.id === nodeId);

    return n ? nodeTitle(wf, n) : nodeId;
  };

  // A way of a decision by its label; none for "then".
  const from = wf.nodes.find((x) => x.id === source);
  const edgeLabel = (o: FlowOutcome) => (o === "done" ? "" : from ? wayLabel(from, o) : outcomeLabel(o));

  // Each one named by what it connects: a graph has dozens.
  const column = wf.states.find((st) => st.id === state)?.name;
  const name = `Add a step between “${titleOf(source)}” and “${titleOf(target)}”${column ? ` in ${column}` : ""}`;

  return (
    <>
      <BaseEdge
        id={id}
        path={path}
        markerEnd={markerEnd}
        style={{ ...style, stroke: outcomeTone(on) }}
        interactionWidth={24}
      />
      <EdgeLabelRenderer>
        {on !== "done" && !shown && (
          <span
            style={{ ...edgeLabelAt(sourceX, sourceY), color: outcomeTone(on), borderColor: outcomeTone(on) }}
            className="pointer-events-none absolute rounded-full border bg-panel px-1.5 text-[10px] leading-4"
          >
            {edgeLabel(on)}
          </span>
        )}
        <button
          type="button"
          aria-label={name}
          title={name}
          onMouseEnter={() => setHoveredEdge(id)}
          onMouseLeave={() => setHoveredEdge(null)}
          onClick={(e) => openAdd(e, { state, between: { from: source, to: target } })}
          style={{
            // Above the line, so the line itself stays clickable.
            transform: `translate(-50%, -100%) translate(${labelX}px, ${labelY - 5}px)`,
          }}
          className={clsx(
            "nodrag nopan pointer-events-auto absolute flex size-6 items-center justify-center rounded-md border border-accent bg-panel text-fg transition-opacity",
            // Faint until the line is hovered or chosen, so it can be found (and tapped) at all.
            shown ? "opacity-100" : "opacity-35 hover:opacity-100 focus-visible:opacity-100",
          )}
        >
          <Plus size={13} aria-hidden="true" />
        </button>
      </EdgeLabelRenderer>
    </>
  );
}

type OutcomeData = { track: number; drop: number; enter: number };

/**
 * An agent step to what its agent's outcome triggers: dashed, not part of a
 * chain. It leaves the step's bottom, runs left to the step's own track in the
 * state's margin, along it, and into the trigger, so one step's lines form one
 * bus that branches into its triggers. Each step enters a trigger at its own
 * height, so two steps' lines never share a stretch.
 */
function OutcomeEdge({ id, sourceX, sourceY, targetX, targetY, selected, data }: EdgeProps<Edge<OutcomeData>>) {
  const { track, drop, enter } = data!;
  const y = sourceY + drop;
  const ty = targetY + enter;
  const path = `M ${sourceX} ${sourceY} V ${y} H ${track} V ${ty} H ${targetX}`;

  return (
    <BaseEdge
      id={id}
      path={path}
      interactionWidth={0}
      style={{ strokeDasharray: "5 5", strokeWidth: selected ? 2 : 1.25, stroke: selected ? "var(--color-done)" : "#6b6256" }}
    />
  );
}

/** A chain continuing on the next row: right, down into the gap, back left, down, in. */
/** Right, down below what stands between (`at`), along, and up into the target. */
function aroundPath(sx: number, sy: number, tx: number, ty: number, at: number): [string, number, number] {
  const r = 14;

  return [`M ${sx} ${sy} H ${sx + r} V ${at} H ${tx - 2 * r} V ${ty} H ${tx}`, (sx + tx) / 2, at];
}

function wrapPath(sx: number, sy: number, tx: number, ty: number): [string, number, number] {
  const mid = ty - (ROW - NODE_H) / 2 - NODE_H / 2;
  const r = 14;

  return [`M ${sx} ${sy} H ${sx + r} V ${mid} H ${tx - r} V ${ty} H ${tx}`, (sx + tx) / 2, mid];
}

/** The outcome a handle stands for; "then" for none. */
const outcomeOf = handleOutcome;

const nodeTypes = { lane: LaneView, band: BandView, step: StepView };
const edgeTypes = { chain: ChainEdge, outcome: OutcomeEdge };

/** Where a picked node goes: into a state, after a node, or between two. */
interface AddTarget {
  state: string;
  /** Into a stage's band: a trigger limited to that stage. */
  stage?: string;
  after?: string;
  /** After `after`, by this outcome. */
  on?: FlowOutcome;
  between?: { from: string; to: string };
}

interface AddMenuState extends AddTarget {
  x: number;
  /** Below the button that opened it… */
  y: number;
  /** …and its top, to open above it when there is more room there. */
  above: number;
}

/** An outcome in words, by the way's label where the node is a decision. */
function wayTitle(wf: Workflow, after: string, on: FlowOutcome) {
  const n = wf.nodes.find((x) => x.id === after);

  return n ? wayLabel(n, on) : outcomeLabel(on);
}

/** What the add menu offers there: triggers in a stage's band, steps after a step, everything in a box. */
function addGroups(menu: AddTarget, wf: Workflow): AddGroup[] {
  const groups: { group: StepGroup; title: string }[] = menu.stage
    ? [{ group: "trigger", title: "When, in this stage" }]
    : menu.between
      ? [{ group: "action", title: "In between" }]
      : menu.after
        ? [
            // Named by the outcome it follows: "If it fails", "No".
            { group: "action", title: wayTitle(wf, menu.after, menu.on ?? "done") },
            { group: "move", title: "Move" },
          ]
        : // In a lane, what starts a chain (steps go on after a node, by its "+"), and the state's gates.
          [
            { group: "trigger", title: "When" },
            ...(menu.state === ANY_STATE ? [] : [{ group: "gate" as const, title: "Gates: before a task enters" }]),
          ];

  return groups.map(({ group, title }) => ({ title, items: stepKinds().filter((k) => k.group === group).map((k) => kindItemIn(wf, menu.state, k)) }));
}

/** A kind of step as an item of the add menu in `state`: "Set the stage" only where there are stages. */
export function kindItemIn(wf: Workflow, state: string, k: StepKind): AddItem {
  const item = kindItem(k);
  const at = wf.states.find((s) => s.id === state);

  if (k.type === "set_stage" && !at?.stages?.length) return { ...item, disabled: `${at?.name ?? "This state"} has no stages: add them on its lane` };

  return item;
}

/** A kind of step as an item of the add menu. */
export const kindItem = (k: StepKind): AddItem => ({
  value: k.type,
  label: k.label,
  from: k.plugin,
  icon: kindIcon(k.type),
  tone: groupTone[k.group],
  round: k.group === "trigger",
});

/** Starts at the top, as wide as the boxes (but readable). */
function InitialView({ width }: { width: number }) {
  const ready = useNodesInitialized();
  const flow = useReactFlow();
  const domWidth = useStore((s) => s.width);
  const done = useRef(false);
  useEffect(() => {
    if (!ready || !domWidth || done.current) return;
    done.current = true;
    // A phone shows part of the graph at a readable size (panning shows the rest), not all of it too small to read.
    const smallest = domWidth < 640 ? 0.8 : 0.45;
    const zoom = Math.min(1, Math.max(smallest, (domWidth - 32) / width));
    void flow.setViewport({ x: 16, y: 16, zoom });
  }, [ready, domWidth, width, flow]);

  return null;
}

/**
 * Fit View: all of it, at a readable size at least; taller than fits then, from
 * its top (centred, the first lane's title would end up under the toolbar).
 */
function FitButton() {
  const flow = useReactFlow();
  const domWidth = useStore((s) => s.width);
  const domHeight = useStore((s) => s.height);

  const fit = () => {
    const all = flow.getNodesBounds(flow.getNodes());
    const zoom = Math.min(1, Math.max(0.75, Math.min((domWidth - 32) / all.width, (domHeight - 32) / all.height)));

    if (all.height * zoom <= domHeight - 32) void flow.fitView({ minZoom: 0.75, maxZoom: 1, padding: 0.1, duration: 300 });
    else void flow.setViewport({ x: 16 - all.x * zoom, y: 16 - all.y * zoom, zoom }, { duration: 300 });
  };

  return (
    <ControlButton onClick={fit} title="Fit view" aria-label="Fit view">
      <Maximize size={12} aria-hidden="true" />
    </ControlButton>
  );
}

/**
 * Brings what was selected into sight: a node picked from the inspector or a
 * list of issues, or one partly off the edge. The inspector covers the right
 * side on a desktop and the lower part on a phone.
 */
function FollowSelection({ selection }: { selection: Selection }) {
  const flow = useReactFlow();
  const domWidth = useStore((s) => s.width);
  const domHeight = useStore((s) => s.height);
  const id = selection?.kind === "node" ? selection.id : selection?.kind === "lane" ? `lane:${selection.id}` : null;
  useEffect(() => {
    if (!id || !domWidth || !domHeight) return;

    // After the inspector opened and the canvas took its new size.
    const t = setTimeout(() => {
      const node = flow.getInternalNode(id);

      if (!node) return;
      const { x, y } = node.internals.positionAbsolute;
      const w = node.measured.width ?? 0;
      const h = node.measured.height ?? 0;
      const { x: vx, y: vy, zoom } = flow.getViewport();
      const phone = domWidth < 640;
      // What is left in sight next to (or above) the inspector: on a phone, down to the sheet's top, measured.
      const canvasTop = document.querySelector(".react-flow")?.getBoundingClientRect().top ?? 0;
      const sheetTop = document.querySelector("[data-sheet]")?.getBoundingClientRect().top;
      const visibleHeight = phone ? Math.max(120, (sheetTop ?? canvasTop + domHeight * 0.38) - canvasTop - 12) : domHeight;
      const left = x * zoom + vx;
      const top = y * zoom + vy;
      // A node whole, with its outputs' "+" (a lane: its start, as it's wider than the canvas next to the inspector).
      const lane = id.startsWith("lane:");
      const inside = left >= 0 && top >= 0 && left + (lane ? Math.min(w, 240) : w + 48) * zoom <= domWidth && top + Math.min(h, 120) * zoom <= visibleHeight;

      if (inside) return;
      // A lane is tall: its top, not its middle.
      const cy = lane ? y + Math.min(h / 2, (visibleHeight / zoom) / 2 - 24) : y + h / 2;
      // On a phone, centred in what the sheet leaves free above it.
      void flow.setCenter(x + Math.min(w / 2, domWidth / zoom / 2 - 16), phone ? cy + (domHeight / 2 - visibleHeight / 2) / zoom : cy, { zoom, duration: 300 });
    }, 60);

    return () => clearTimeout(t);
  }, [id, flow, domWidth, domHeight]);

  return null;
}

/** Reports how many nodes fit in a row, when the window (not a side panel) changes the canvas's width. */
function ColumnWatch({ onColumns }: { onColumns: (n: number) => void }) {
  const domWidth = useStore((s) => s.width);
  const windowWidth = useRef(0);
  useEffect(() => {
    if (!domWidth || window.innerWidth === windowWidth.current) return;
    windowWidth.current = window.innerWidth;
    onColumns(columnsFor(domWidth));
  }, [domWidth, onColumns]);

  return null;
}

/** The workflow as a node graph: one box per state, nodes chained by edges. */
export function WorkflowCanvas(props: CanvasProps) {
  return (
    <ReactFlowProvider>
      <Canvas {...props} />
    </ReactFlowProvider>
  );
}

interface CanvasProps {
  value: Workflow;
  onChange: (wf: Workflow) => void;
  selection: Selection;
  onSelect: (s: Selection) => void;
  /** Place nodes automatically in rows of `columns`. */
  auto: boolean;
  columns: number;
  onColumns: (n: number) => void;
  /** What an added block couldn't wire, marked on its node or column. */
  issues?: BlockIssue[];
}

function Canvas({ value: wf, onChange, selection, onSelect, auto: arrange, columns, onColumns, issues }: CanvasProps) {
  // A phone always lays it out, one node a row, in lanes as wide as the screen: places set on a wide screen don't fit there (they stay saved).
  const narrow = columns < 3;
  const auto = arrange || narrow;
  // What's drawn: the draft, or the draft laid out automatically.
  const shown = useMemo(() => (auto ? autoLayout(wf, columns) : wf), [wf, auto, columns]);
  const bands = useMemo(() => stageBands(shown), [shown]);
  const { lanes, width } = useMemo(() => layout(shown, narrow ? rowWidth(columns) : Math.max(rowWidth(columns), MIN_WIDTH), bands), [shown, narrow, columns, bands]);
  const [focus, setFocus] = useState<{ state: string; stage: string } | null>(null);
  const [menu, setMenu] = useState<AddMenuState | null>(null);
  const navigate = useNavigate();
  const [hoveredEdge, setHovered] = useState<string | null>(null);
  // Hiding waits a moment, so the pointer can move from the line onto its "+".
  const hideTimer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const setHoveredEdge = useCallback((id: string | null) => {
    clearTimeout(hideTimer.current);

    if (id) setHovered(id);
    else hideTimer.current = setTimeout(() => setHovered(null), 250);
  }, []);

  // Said next to the step it is about (screen coordinates under it), or at the canvas's top.
  const [notice, setNoticeAt] = useState<{ text: string; x?: number; y?: number } | null>(null);

  const setNotice = useCallback((text: string, nodeId?: string) => {
    const r = nodeId ? document.querySelector(`.react-flow__node[data-id="${CSS.escape(nodeId)}"]`)?.getBoundingClientRect() : undefined;

    setNoticeAt(r ? { text, x: r.left + r.width / 2, y: r.bottom + 8 } : { text });
  }, []);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNoticeAt(null), 3500);

    return () => clearTimeout(t);
  }, [notice]);

  // A selected move or button lights up the state it goes to and what starts
  // there; a selected arrival, the moves that lead to it.
  const linked = useMemo(() => (selection?.kind === "node" ? related(wf, selection.id) : { nodes: new Set<string>() }), [wf, selection]);
  const moveTarget = linked.lane;

  const derived = useMemo<Node[]>(() => {
    const laneNodes: LaneNode[] = lanes.map((lane) => ({
      id: `lane:${lane.id}`,
      type: "lane",
      position: { x: 0, y: lane.y },
      style: { width, height: lane.height },
      draggable: false,
      deletable: false,
      selectable: false,
      selected: selection?.kind === "lane" && selection.id === lane.id,
      data: { lane, width, target: lane.id === moveTarget },
      zIndex: 0,
    }));

    const bandNodes: BandNode[] = lanes.flatMap((lane) =>
      (bands.get(lane.id) ?? []).map((band) => ({
        id: `band:${lane.id}:${band.stage}`,
        type: "band" as const,
        parentId: `lane:${lane.id}`,
        position: { x: 10, y: HEAD + band.top },
        // Clicks go through to the box, except on the header's button.
        style: { width: width - 20, height: band.bottom - band.top + 10, pointerEvents: "none" as const },
        draggable: false,
        deletable: false,
        selectable: false,
        data: { state: lane.id, band, index: shown.states.find((s) => s.id === lane.id)!.stages!.findIndex((s) => s.id === band.stage) },
        zIndex: 0,
      })),
    );

    const stepNodes: StepNode[] = shown.nodes.map((n) => ({
      id: n.id,
      type: "step",
      ariaLabel: nodeTitle(shown, n),
      parentId: `lane:${n.state}`,
      position: { x: PAD + n.x, y: HEAD + n.y },
      data: { node: n, related: linked.nodes.has(n.id) },
      selected: selection?.kind === "node" && selection.id === n.id,
      zIndex: 1,
    }));

    return [...laneNodes, ...bandNodes, ...stepNodes];
  }, [shown, lanes, bands, width, selection, moveTarget, linked]);

  const [nodes, setNodes] = useState<Node[]>(derived);
  useEffect(() => setNodes(derived), [derived]);

  const edges = useMemo<Edge[]>(
    () => {
      const chained: Edge[] = wf.edges.map((e) => ({
        id: `${e.from}->${e.to}`,
        type: "chain",
        source: e.from,
        sourceHandle: handleId(e.on),
        target: e.to,
        data: { on: e.on },
        selected: selection?.kind === "edge" && selection.from === e.from && selection.to === e.to,
        zIndex: 1,
      }));

      // What an agent's outcome triggers, lit while either end is selected.
      const sel = selection?.kind === "node" ? selection.id : undefined;
      const links = outcomes(wf);

      // Each agent step gets its own track in its state's left margin.
      const sources = [...new Set(links.map((o) => o.from))]
        .map((id) => shown.nodes.find((n) => n.id === id)!)
        .sort((a, b) => a.y - b.y || a.x - b.x);

      const track = new Map(sources.map((n) => [n.id, 5 + 7 * (sources.filter((m) => m.state === n.state).indexOf(n) % 3)]));
      // Where each line enters its trigger: spread around the middle, the outer track higher.
      const order = new Map(sources.map((n, i) => [n.id, i]));

      const enter = (o: { from: string; to: string }) => {
        const into = links.filter((l) => l.to === o.to).sort((a, b) => order.get(a.from)! - order.get(b.from)!);

        return (into.indexOf(o) - (into.length - 1) / 2) * 12;
      };

      const results: Edge<OutcomeData>[] = links.map((o) => ({
        id: `outcome:${o.from}->${o.to}`,
        type: "outcome",
        source: o.from,
        target: o.to,
        sourceHandle: "outcome",
        targetHandle: "outcome",
        data: { track: track.get(o.from)!, drop: 12, enter: enter(o) },
        selectable: false,
        deletable: false,
        focusable: false,
        selected: sel === o.from || sel === o.to,
        zIndex: 0,
      }));

      return [...results, ...chained];
    },
    [wf, shown, selection],
  );

  const ctx = useMemo<Ctx>(
    () => ({
      wf,
      loose: unconnected(wf),
      checkNodes: group((issues ?? []).filter((i) => i.node), (i) => i.node!),
      checkLanes: group((issues ?? []).filter((i) => !i.node), (i) => i.state),
      wired: new Set(wf.edges.flatMap((e) => [`${e.from}|${e.on}`, intoKey(e.to)])),
      hoveredEdge,
      setHoveredEdge,
      openAdd: (e, target) => {
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        setMenu({ x: r.left, y: r.bottom + 6, above: r.top - 6, ...target });
      },
      select: onSelect,
      focus,
      setFocus,
    }),
    [wf, onSelect, hoveredEdge, setHoveredEdge, focus, issues],
  );

  const onNodesChange = useCallback((changes: NodeChange[]) => {
    // Only dragging is live; everything else goes through the draft.
    const live = changes.filter((c) => c.type === "position" || c.type === "dimensions");

    if (live.length) setNodes((ns) => applyNodeChanges(live, ns));
  }, []);

  /**
   * A dropped node joins the state box it's over, unless it's part of a chain
   * (chains stay in one state). With automatic placement only the box counts.
   */
  const onNodeDragStop = useCallback<OnNodeDrag>(
    (_, dragged) => {
      const n = wf.nodes.find((x) => x.id === dragged.id);

      if (!n || dragged.type !== "step") return;
      const parent = lanes.find((l) => `lane:${l.id}` === dragged.parentId)!;
      const absY = parent.y + dragged.position.y;
      const mid = absY + NODE_H / 2;

      const lane =
        lanes.find((l) => mid >= l.y && mid <= l.y + l.height) ??
        lanes.reduce((best, l) => (Math.abs(l.y + l.height / 2 - mid) < Math.abs(best.y + best.height / 2 - mid) ? l : best));

      const back = () => setNodes(derived);

      if (lane.id !== n.state && isConnected(wf, n.id)) {
        setNotice("Connected nodes stay in their state. To move a whole chain, change “Belongs to” in its settings.", n.id);

        return back();
      }

      if (auto) {
        // Said, not just snapped back: the place is the layout's while it arranges itself.
        if (lane.id === n.state) {
          setNotice("Arranged automatically: steps keep their places. Turn off “Arrange automatically” to place them by hand.", n.id);

          return back();
        }

        return onChange(setNodeState(wf, n.id, lane.id));
      }

      const snap = (v: number) => Math.max(0, Math.round(v / 10) * 10);

      const moved = {
        ...n,
        state: lane.id,
        x: snap(dragged.position.x - PAD),
        y: snap(absY - lane.y - HEAD),
      };

      // Not on top of another node, hiding it: below it instead, where there's room.
      const overlaps = () => wf.nodes.some((x) => x.id !== n.id && x.state === moved.state && Math.abs(x.x - moved.x) < NODE_W && Math.abs(x.y - moved.y) < NODE_H);

      while (overlaps()) moved.y += NODE_H + 20;

      onChange({
        ...wf,
        nodes: wf.nodes.map((x) => (x.id === n.id ? moved : x)),
      });
    },
    [wf, lanes, derived, auto, onChange],
  );

  const pick = (type: NodeKind) => {
    if (!menu) return;

    const added = menu.between
      ? insertBetween(wf, menu.between.from, menu.between.to, type)
      : addNode(wf, menu.state, type, menu.after, menu.on);

    const { id } = added;

    // Added in a stage's band: the trigger is limited to that stage.
    const next = menu.stage
      ? { ...added.wf, nodes: added.wf.nodes.map((n) => (n.id === id ? { ...n, stages: [menu.stage!] } : n)) }
      : added.wf;

    onChange(next);
    onSelect({ kind: "node", id });
    setMenu(null);
    setHovered(null);
  };

  const isValidConnection = useCallback(
    (c: Connection | Edge) => !!c.source && !!c.target && !c.target.startsWith("lane:") && canConnect(wf, c.source, c.target, outcomeOf(c.sourceHandle)),
    [wf],
  );

  return (
    <EditorContext.Provider value={ctx}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        colorMode="dark"
        onNodesChange={onNodesChange}
        onNodeDragStop={onNodeDragStop}
        onConnect={(c) => c.source && c.target && onChange(connect(wf, c.source, c.target, outcomeOf(c.sourceHandle)))}
        isValidConnection={isValidConnection}
        // Dropped on a node it can't go to: why, not nothing.
        onConnectEnd={(_, state) => {
          const from = state.fromNode?.id;
          const to = state.toNode?.id;

          if (state.isValid || !from || !to || to.startsWith("lane:")) return;
          const why = connectProblem(wf, from, to, outcomeOf(state.fromHandle?.id ?? null));

          if (why) setNotice(why, to);
        }}
        // A click on a state box's empty space deselects, like one on the canvas.
        onNodeClick={(_, n) => onSelect(n.type === "step" ? { kind: "node", id: n.id } : null)}
        // Enter or Space on a focused step opens it, as a click does.
        onKeyDown={(e) => {
          const el = e.target instanceof HTMLElement && e.target.classList.contains("react-flow__node-step") ? e.target : null;

          if (el?.dataset.id && (e.key === "Enter" || e.key === " ")) onSelect({ kind: "node", id: el.dataset.id });
        }}
        onEdgeClick={(_, e) => e.type === "chain" && onSelect({ kind: "edge", from: e.source, to: e.target })}
        onEdgeMouseEnter={(_, e) => e.type === "chain" && setHoveredEdge(e.id)}
        onEdgeMouseLeave={() => setHoveredEdge(null)}
        onPaneClick={() => onSelect(null)}
        onDelete={({ nodes: ns, edges: es }) => {
          let next = deleteNodes(
            wf,
            ns.filter((n) => n.type === "step").map((n) => n.id),
          );

          for (const e of es) next = disconnect(next, e.source, e.target);
          onChange(next);
          onSelect(null);
        }}
        deleteKeyCode={["Backspace", "Delete"]}
        panOnScroll
        zoomOnPinch
        minZoom={0.25}
        maxZoom={1.5}
        proOptions={{ hideAttribution: true }}
        connectionRadius={28}
      >
        <Background variant={BackgroundVariant.Dots} gap={20} size={1} color="#3a332a" />
        {/* Fitting everything stops at a readable size: past it, the canvas pans. */}
        <Controls showInteractive={false} showFitView={false} position="bottom-right">
          <FitButton />
        </Controls>
        <InitialView width={width} />
        <FollowSelection selection={selection} />
        <ColumnWatch onColumns={onColumns} />
      </ReactFlow>
      {notice && (
        <p
          role="status"
          style={notice.x === undefined ? undefined : { left: Math.max(8, Math.min(notice.x - 160, window.innerWidth - 328)), top: Math.min(notice.y ?? 0, window.innerHeight - 96) }}
          className={clsx(
            "pointer-events-none z-30 rounded-lg border border-line-strong bg-panel px-3 py-2 text-[12.5px] text-fg-2 shadow-xl",
            notice.x === undefined ? "absolute top-3 left-1/2 w-max max-w-[90%] -translate-x-1/2" : "fixed w-80",
          )}
        >
          {notice.text}
        </p>
      )}
      {menu && (
        <AddMenu
          at={menu}
          groups={addGroups(menu, wf)}
          onPick={(v) => {
            const k = stepKinds().find((x) => x.type === v);

            if (k) pick(k.type);
          }}
          onClose={() => setMenu(null)}
          more={{ label: "More steps from plugins…", detail: "Steps and gates come from plugins", onPick: () => void navigate({ to: "/marketplace/$category", params: { category: "automation" }, search: { back: location.pathname + location.search, backLabel: "the workflow" } }) }}
        />
      )}
    </EditorContext.Provider>
  );
}
