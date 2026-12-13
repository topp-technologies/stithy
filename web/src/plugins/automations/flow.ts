import type { FlowEdge, Flow, FlowNode, FlowOutcome } from "../../api";
import type { ProjectAction, ProjectTrigger } from "../../flowKinds";
import { canFail, isTriggerKind, kindLabel } from "../../flowKinds";
import { carriedOutcome } from "../../flowOutcome";
import { testText } from "../../workflowEdit";

// An automation's flow: its triggers wired to steps, each going on by how it
// ended (crates/stithyd/src/services/automations/flow.rs).

export type TriggerNode = FlowNode & ProjectTrigger;

export type StepNode = FlowNode & ProjectAction;

export const isTrigger = (n: FlowNode): n is TriggerNode => isTriggerKind(n.type);

export const isStep = (n: FlowNode): n is StepNode => !isTriggerKind(n.type);

export const triggersOf = (flow: Flow): TriggerNode[] => flow.nodes.filter(isTrigger);

export const stepsOf = (flow: Flow): StepNode[] => flow.nodes.filter(isStep);

/** The node's trigger, without where it sits. */
export function triggerOf(n: TriggerNode): ProjectTrigger {
  const { id: _id, label: _label, x: _x, y: _y, ...trigger } = n;

  return trigger;
}

/** The node's step, without where it sits. */
export function actionOf(n: StepNode): ProjectAction {
  const { id: _id, label: _label, x: _x, y: _y, ...action } = n;

  return action;
}

/** Node sizes and spacing on the canvas, in canvas pixels. */
export const NODE_W = 260;

export const NODE_H = 76;

export const COLUMN = 340;

export const ROW = 110;

/** The ways a node can end, each a handle of its own. */
export function outcomesOf(n: FlowNode): FlowOutcome[] {
  if (isTrigger(n)) return ["done"];

  if (n.type === "if") return ["yes", "no"];

  return canFail(n.type) ? ["done", "failed"] : ["done"];
}

export { outcomeLabel } from "../../flowOutcome";

export { kindLabel } from "../../flowKinds";

/** What the node is called: its name, else what it is (as the server names it). */
export function nodeTitle(n: FlowNode): string {
  if (n.label?.trim()) return n.label;

  // The board assistant is "the assistant" in a run's steps; here the editor's word.
  return kindLabel(n.type);
}

/** At most `n` characters of a text's first line, cut with "…". */
const shortLine = (text: string, n = 28) => {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? "";

  return line.length > n ? `${line.slice(0, n - 1)}…` : line;
};

/**
 * A node as a sentence or a list names it: its name, else what it is with
 * what it does, so two unnamed "Create a task" steps differ
 * ("Create a task “Nightly report”", "Run a command “npm test”").
 */
export function nodeRef(n: FlowNode, filled?: string): string {
  const title = nodeTitle(n);

  if (n.label?.trim() || !isStep(n)) return title;

  // An If reads as its test: "If {{output}} contains “FAIL”".
  if (n.type === "if") return `${title} ${shortLine(testText(n.value, n.test, n.pattern), 48)}`;

  // `filled`: its text with the placeholders filled in as a run now would (‹input› where only a run knows).
  const what =
    filled ?? (n.type === "create_task" ? n.title : n.type === "run_command" ? n.command : n.type === "start_session" || n.type === "ask_assistant" ? n.prompt : "");

  return shortLine(what) ? `${title} “${shortLine(what)}”` : title;
}

/** A new id, not used in the flow yet. */
export function freshId(flow: Flow, base: string): string {
  const ids = new Set(flow.nodes.map((n) => n.id));

  for (let i = 1; ; i++) {
    const id = `${base}${i}`;

    if (!ids.has(id)) return id;
  }
}

/** Where a node added after `from` (by `on`) goes: to its right, in the outcome's row. */
function placeAfter(flow: Flow, from: FlowNode, on: FlowOutcome) {
  const row = Math.max(0, outcomesOf(from).indexOf(on));
  const x = from.x + COLUMN;
  let y = from.y + row * ROW;

  // Below whatever is there already.
  while (flow.nodes.some((n) => Math.abs(n.x - x) < NODE_W && Math.abs(n.y - y) < NODE_H + 20)) y += ROW;

  return { x, y };
}

/** Where a new trigger goes: below the others, at the left. */
function placeTrigger(flow: Flow) {
  const ys = triggersOf(flow).map((n) => n.y);

  return { x: 0, y: ys.length ? Math.max(...ys) + ROW : 0 };
}

/** Adds a trigger or a step; after `from` by `on`, wired to it. */
export function addNode(
  flow: Flow,
  what: ProjectTrigger | ProjectAction,
  after?: { from: string; on: FlowOutcome },
) {
  const trigger = isTriggerKind(what.type);
  const id = freshId(flow, trigger ? "trigger" : "step");
  const from = after && flow.nodes.find((n) => n.id === after.from);
  const at = from && after ? placeAfter(flow, from, after.on) : trigger ? placeTrigger(flow) : { x: COLUMN, y: 0 };
  // SAFETY: `what` is a trigger or a step, and the node is it with an id and a place.
  const node = { id, state: "", ...at, ...what } as FlowNode;
  const edges = after && from ? [...flow.edges, { from: after.from, to: id, on: after.on }] : flow.edges;

  return { flow: { nodes: [...flow.nodes, node], edges }, id };
}

/**
 * Adds a trigger or step where nothing says where it goes (the canvas's own Add), wired in so it
 * isn't left loose: a trigger starts what the other triggers start (they are alternatives), or the
 * first step when none does; a step is started by the triggers that start nothing yet.
 */
export function addConnected(flow: Flow, what: ProjectTrigger | ProjectAction) {
  const added = addNode(flow, what);
  const node = added.flow.nodes.find((n) => n.id === added.id)!;
  const others = flow.nodes.filter(isTrigger);
  const steps = flow.nodes.filter((n) => !isTrigger(n));

  if (isTrigger(node)) {
    const started = [...new Set(flow.edges.filter((e) => others.some((t) => t.id === e.from)).map((e) => e.to))];
    const roots = steps.filter((s) => !flow.edges.some((e) => e.to === s.id));
    const targets = started.length > 0 ? started : roots.slice(0, 1).map((s) => s.id);

    return { ...added, flow: targets.reduce((f, to) => connect(f, { from: node.id, to, on: "done" }), added.flow) };
  }

  const idle = others.filter((t) => !flow.edges.some((e) => e.from === t.id));

  return { ...added, flow: idle.reduce((f, t) => connect(f, { from: t.id, to: node.id, on: "done" }), added.flow) };
}

export const sameEdge = (a: FlowEdge, b: FlowEdge) => a.from === b.from && a.to === b.to && a.on === b.on;

/** Wires `from` (when it ends by `on`) to `to`; no-op when it is already, or impossible. */
export function connect(flow: Flow, edge: FlowEdge): Flow {
  const to = flow.nodes.find((n) => n.id === edge.to);
  const from = flow.nodes.find((n) => n.id === edge.from);

  if (!to || !from || isTrigger(to) || !outcomesOf(from).includes(edge.on)) return flow;

  if (flow.edges.some((e) => sameEdge(e, edge))) return flow;

  return { ...flow, edges: [...flow.edges, edge] };
}

export function disconnect(flow: Flow, edge: FlowEdge): Flow {
  return { ...flow, edges: flow.edges.filter((e) => !sameEdge(e, edge)) };
}

/** Removes nodes and their connections. */
export function removeNodes(flow: Flow, ids: string[]): Flow {
  const gone = new Set(ids);

  return {
    nodes: flow.nodes.filter((n) => !gone.has(n.id)),
    edges: flow.edges.filter((e) => !gone.has(e.from) && !gone.has(e.to)),
  };
}

export function updateNode(flow: Flow, id: string, change: (n: FlowNode) => FlowNode): Flow {
  return { ...flow, nodes: flow.nodes.map((n) => (n.id === id ? change(n) : n)) };
}

/** Replaces a node's trigger or step, keeping its id, name and place. */
export function replaceKind(flow: Flow, id: string, what: ProjectTrigger | ProjectAction): Flow {
  const next = updateNode(flow, id, (n) => {
    // SAFETY: the same node, with its trigger or step swapped for another of the same group.
    return { id: n.id, label: n.label, x: n.x, y: n.y, ...what } as FlowNode;
  });

  const node = next.nodes.find((n) => n.id === id);

  if (!node) return next;
  // An If's Yes and No go on as Then and If it fails, and back; what the new kind can't end by goes.
  const outs = outcomesOf(node);

  const edges = next.edges.flatMap((e) => {
    if (e.from !== id) return [e];
    const on = carriedOutcome(e.on, outs);

    return on ? [{ ...e, on }] : [];
  });

  return { ...next, edges };
}

/** Where a node goes on to, by outcome. */
export const targetsOf = (flow: Flow, id: string, on: FlowOutcome) =>
  flow.edges.filter((e) => e.from === id && e.on === on).flatMap((e) => flow.nodes.filter((n) => n.id === e.to));

/** The steps in the order they're reached from the triggers, then any left over. */
export function inOrder(flow: Flow): StepNode[] {
  const seen = new Set<string>();
  const queue = triggersOf(flow).map((t) => t.id);
  const out: StepNode[] = [];

  while (queue.length) {
    const id = queue.shift()!;

    if (seen.has(id)) continue;
    seen.add(id);
    const node = flow.nodes.find((n) => n.id === id);

    if (node && isStep(node)) out.push(node);
    queue.push(...flow.edges.filter((e) => e.from === id).map((e) => e.to));
  }

  return [...out, ...stepsOf(flow).filter((n) => !seen.has(n.id))];
}

/**
 * The steps as they run, in words: "A → If … → Yes: B / No: C", a failure
 * branch as "(if it fails: D)", steps side by side as "B + C", a loop back
 * as "B (again)". Texts filled in from `examples` where given.
 */
export function flowLine(flow: Flow, examples: Record<string, string> = {}): string {
  const node = (id: string) => flow.nodes.find((n) => n.id === id);
  const to = (id: string, on: FlowOutcome) => flow.edges.filter((e) => e.from === id && e.on === on).map((e) => e.to);
  const named = (n: FlowNode) => nodeRef(n, n.type === "if" ? undefined : examples[n.id]);

  const chain = (id: string, seen: Set<string>): string => {
    const n = node(id);

    if (!n) return "";

    if (seen.has(id)) return `${named(n)} (again)`;
    const on = new Set(seen).add(id);
    const after = (ids: string[]) => ids.map((x) => chain(x, on)).join(" + ");

    if (n.type === "if") {
      const yes = after(to(id, "yes"));
      const no = after(to(id, "no"));

      return `${named(n)}${yes || no ? ` → ${[yes && `Yes: ${yes}`, no && `No: ${no}`].filter(Boolean).join(" / ")}` : ""}`;
    }

    const then = after(to(id, "done"));
    const failed = after(to(id, "failed"));

    return `${named(n)}${failed ? ` (if it fails: ${failed})` : ""}${then ? ` → ${then}` : ""}`;
  };

  const first = [...new Set(triggersOf(flow).flatMap((t) => to(t.id, "done")))];

  return first.map((id) => chain(id, new Set())).join(" + ");
}

/** Steps no trigger leads to: they would never run. */
export function unreached(flow: Flow): Set<string> {
  const reached = new Set<string>();
  const queue = triggersOf(flow).map((t) => t.id);

  while (queue.length) {
    const id = queue.shift()!;

    if (reached.has(id)) continue;
    reached.add(id);
    queue.push(...flow.edges.filter((e) => e.from === id).map((e) => e.to));
  }

  return new Set(stepsOf(flow).flatMap((n) => (reached.has(n.id) ? [] : [n.id])));
}

/** Whether a pattern parses (the browser's flavour; the server's differs in details, and checks again). */
function regexParses(pattern: string): boolean {
  try {
    // Inline flags such as (?i) are the server's; the browser has no such syntax.
    new RegExp(pattern.replace(/^\(\?[a-z]+\)/, ""));

    return true;
  } catch {
    return false;
  }
}

/** What keeps it from saving, as the server would say it. */
export function flowProblems(flow: Flow): string[] {
  const out: string[] = [];

  if (!triggersOf(flow).length) out.push("Add a trigger: what starts it.");

  if (!stepsOf(flow).length) out.push("Add a step: what it does.");

  if (triggersOf(flow).filter((t) => t.type === "webhook").length > 1) out.push("An automation has one webhook address: use one webhook trigger.");

  for (const t of triggersOf(flow)) {
    if (t.type === "finished" && !t.automation) out.push(`${nodeRef(t)}: pick the automation it runs after.`);

    if ((t.type === "finished" || t.type === "checks" || t.type === "issue") && t.on.length === 0) out.push(`${nodeRef(t)}: tick when it runs.`);
  }

  // What the server would refuse on saving, shown before.
  for (const s of stepsOf(flow)) {
    if (s.type === "if" && s.test !== "empty" && !s.pattern.trim()) out.push(`${nodeRef(s)}: enter what to look for.`);

    if (s.type === "if" && s.test === "matches" && s.pattern.trim() && !regexParses(s.pattern)) out.push(`${nodeRef(s)}: the pattern isn't a regular expression.`);

    if (s.type === "if" && flow.edges.some((e) => e.from === s.id && e.to === s.id)) out.push(`${nodeRef(s)} leads to itself: it would decide the same way again.`);

    if ((s.type === "start_session" || s.type === "ask_assistant") && !s.prompt.trim()) out.push(`${nodeRef(s)}: the prompt is empty.`);

    if (s.type === "create_task" && !s.title.trim()) out.push(`${nodeRef(s)}: the task needs a title.`);

    if (s.type === "run_command" && !s.command.trim()) out.push(`${nodeRef(s)}: the command is empty.`);
  }

  for (const id of unreached(flow)) {
    const n = flow.nodes.find((x) => x.id === id);

    if (n) out.push(`${nodeRef(n)} isn't connected to a trigger.`);
  }

  for (const t of triggersOf(flow)) if (!flow.edges.some((e) => e.from === t.id)) out.push(`${nodeRef(t)} starts nothing: connect it to a step.`);

  return out;
}

export const startsAgent = (a: { type: string }) => a.type === "start_session" || a.type === "ask_assistant";

export const flowStartsAgent = (flow: Flow) => stepsOf(flow).some(startsAgent);

/** One node a row, in the order a run reaches them, for a phone's narrow canvas. */
export function stack(flow: Flow): Flow {
  const order: FlowNode[] = [...triggersOf(flow), ...inOrder(flow)];
  const rest = flow.nodes.filter((n) => !order.includes(n));

  return { ...flow, nodes: [...order, ...rest].map((n, i) => ({ ...n, x: 0, y: i * ROW })) };
}

/** Lays the nodes out in columns by their distance from a trigger. */
export function tidy(flow: Flow): Flow {
  // A line back to a step on the way there (a loop) doesn't count for where a step goes.
  const back = new Set<FlowEdge>();
  const onWay = new Set<string>();
  const done = new Set<string>();

  const walk = (id: string) => {
    onWay.add(id);

    for (const e of flow.edges.filter((x) => x.from === id)) {
      if (onWay.has(e.to)) back.add(e);
      else if (!done.has(e.to)) walk(e.to);
    }

    onWay.delete(id);
    done.add(id);
  };

  for (const t of triggersOf(flow)) walk(t.id);
  const forward = flow.edges.filter((e) => !back.has(e));

  // Each step a column after the furthest step leading to it, so the lines all go right.
  const depth = new Map<string, number>();
  const ins = new Map(flow.nodes.map((n) => [n.id, forward.filter((e) => e.to === n.id).length]));
  const queue = triggersOf(flow).map((t) => t.id);

  for (const id of queue) depth.set(id, 0);

  while (queue.length) {
    const id = queue.shift()!;
    const d = depth.get(id)!;

    for (const e of forward.filter((x) => x.from === id)) {
      depth.set(e.to, Math.max(depth.get(e.to) ?? 0, d + 1));
      ins.set(e.to, (ins.get(e.to) ?? 1) - 1);

      if (ins.get(e.to) === 0) queue.push(e.to);
    }
  }

  const rows = new Map<number, number>();

  const place = (n: FlowNode) => {
    const col = depth.get(n.id) ?? 1;
    const row = rows.get(col) ?? 0;
    rows.set(col, row + 1);

    return { ...n, x: col * COLUMN, y: row * ROW };
  };

  // In the order they're reached, so a chain reads along one row.
  const order = [...triggersOf(flow), ...inOrder(flow)];

  return { ...flow, nodes: order.map(place) };
}
