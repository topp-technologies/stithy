import type { Step, StepType, TaskButton, Workflow, FlowNode, WorkflowStage } from "./api";
import type { BranchEvent, DecisionChoice, FlowOutcome, FlowTest, PrEvent, FlowEdge, KindGroup } from "./gen";
import { canFail, flowKinds, kindInfo } from "./flowKinds";
import { isStepType } from "./flowIcons";
import { carriedOutcome, outcomeLabel, wayWords } from "./flowOutcome";
import { preferredHarness, shortHarnessName } from "./harnessCatalog";
import { modeLabel } from "./modes";
import { jsonObject, type JsonValue } from "./parse";
import { waitSpan } from "./schedule";
import { isPluginKind, pluginStep, pluginSummary, schemaDefaults, type PluginKind } from "./plugins";

const VALID_ID = /^[a-z0-9_-]{1,40}$/;

/** Group of nodes that apply in every state. */
export const ANY_STATE = "*";

/** Node size and spacing on the canvas, in canvas pixels. */
export const NODE_W = 250;
export const NODE_H = 76;
export const COLUMN = 300;
export const ROW = 110;

/** An id from a name ("Plan review" → "plan_review"), unique among `taken`. */
export function uniqueId(name: string, taken: Iterable<string>): string {
  const used = new Set(taken);

  const base =
    name
      .toLowerCase()
      .normalize("NFKD")
      .replace(/[^a-z0-9]+/g, "_")
      .replace(/^_+|_+$/g, "")
      .slice(0, 36) || "state";

  let id = base;

  for (let n = 2; used.has(id); n++) id = `${base}_${n}`;

  return id;
}

export type StepGroup = KindGroup;

/** A kind of node: Stithy's own, or a plugin's (`<plugin>/<kind>`). */
export type NodeKind = StepType | PluginKind;

export interface StepKind {
  type: NodeKind;
  group: StepGroup;
  label: string;
  hint: string;
  /** The plugin it comes from: its name. */
  plugin?: string;
}

/** The kinds a workflow offers, in the server's order (a plugin's after Stithy's). */
export const stepKinds = (): StepKind[] =>
  flowKinds("task").flatMap((k) => (isStepType(k.id) || isPluginKind(k.id) ? [{ type: k.id, group: k.group, label: k.label, hint: k.hint, plugin: k.plugin_name ?? k.plugin }] : []));

/** What can happen on a pull request, as the editor names it. */
export const branchEventLabel: Record<BranchEvent, string> = {
  behind: "behind the default branch",
  checks_failed: "checks failed",
  checks_passed: "checks passed",
};

export const prEventLabel: Record<PrEvent, string> = {
  comments: "new comments",
  approved: "approved",
  merged: "merged",
  closed: "closed",
  commits: "others' commits",
  checks_failed: "checks failed",
  checks_passed: "checks passed",
};

export function stepKind(type: NodeKind): StepKind {
  // A step this page doesn't know (the server is newer than the open page): shown, not a crash.
  // A plugin's that isn't running (stopped, removed): named by its id.
  const known = stepKinds().find((k) => k.type === type);

  if (known) return known;

  if (isPluginKind(type)) return { type, group: kindInfo(type)?.group ?? "action", label: type, hint: "Its plugin isn't running here (Marketplace → Installed)." };

  return { type, group: "action", label: type.replace(/_/g, " "), hint: "Reload the page to edit it." };
}

export const isTrigger = (s: Step) => stepKind(s.type).group === "trigger";

/** A gate: asked before a task enters its state, never wired. */
export const isGate = (s: Step) => s.type === "checks_passed" || s.type === "require" || (isPluginKind(s.type) && kindInfo(s.type)?.group === "gate");

export function newStep(type: NodeKind, wf: Workflow, state: string): Step {
  if (isPluginKind(type)) return pluginStep(type, schemaDefaults(type));

  switch (type) {
    case "button":
      return { type, by: "people" };
    case "start_session":
      // What follows it goes on after its turn: what a chain built by hand means.
      return { type, harness: preferredHarness(), prompt: "{{task.title}}\n\n{{task.description}}", wait: true };
    case "send_prompt":
      return { type, prompt: "" };
    case "set_mode":
      return { type, mode: "acceptEdits" };
    case "capture_document":
      return { type, name: "plan" };
    case "record_round":
      return { type, loop: "review", verdict: "changes", limit: 3 };
    case "pull_request":
      return { type, on: ["comments"] };
    case "branch":
      return { type, on: ["behind"] };
    case "waited":
      return { type, minutes: 24 * 60 };
    case "open_pull_request":
      return { type, draft: false };
    case "set_ticket_status":
      return { type, status: "" };
    case "run_command":
      return { type, command: "" };
    case "if":
      return { type, value: "{{output}}", test: "contains", pattern: "" };
    case "decide":
      return {
        type,
        harness: preferredHarness(),
        prompt: "Does the work on {{task.title}} need a review?",
        choices: [
          { name: "review", when: "It changes how something behaves" },
          { name: "skip_review", when: "Only comments, docs or a typo changed" },
        ],
      };
    case "decide_by_script":
      return {
        type,
        // An example: few lines changed (not committed yet) skip the review.
        command: "changed=$(git diff HEAD --numstat | awk '{ n += $1 + $2 } END { print n + 0 }')\nif [ \"$changed\" -lt 20 ]; then echo skip_review; else echo review; fi",
        choices: [{ name: "review" }, { name: "skip_review" }],
      };
    case "entered":
      // From anywhere, as its settings say; "only from" is ticked there.
      return { type, from: [] };
    case "checks_passed":
      return { type, let_through: false };
    case "require":
      return { type, value: "{{doc.summary}}", test: "empty", pattern: "", not: true };

    case "set_stage": {
      const stages = wf.states.find((s) => s.id === state)?.stages ?? [];

      return { type, stage: stages[1]?.id ?? stages[0]?.id ?? "" };
    }

    case "move_to": {
      const i = wf.states.findIndex((s) => s.id === state);
      const next = wf.states[i + 1] ?? wf.states.find((s) => s.id !== state) ?? wf.states[0];

      return { type, to: next?.id ?? "" };
    }

    default:
      // SAFETY: the other step types need nothing besides their type.
      return { type } as Step;
  }
}

export const stateName = (wf: Workflow, id: string) => (id === ANY_STATE ? "Any state" : (wf.states.find((s) => s.id === id)?.name ?? id));

/** The node's caption: its label, else what it does. */
export function nodeTitle(wf: Workflow, n: FlowNode): string {
  if (n.label?.trim()) return n.label;

  if (n.type === "move_to") return `Move to ${placeName(wf, placeKey(n.to, n.stage))}`;

  if (n.type === "set_stage") return `→ ${stageName(wf, n.state, n.stage)}`;

  if (n.type === "entered") {
    const into = n.stages?.length ? `Arrives in ${n.stages.map((id) => stageName(wf, n.state, id)).join(" or ")}` : "";
    const from = n.from?.length ? `from ${n.from.map((key) => placeName(wf, key)).join(" or ")}` : "";

    if (into || from) return into ? `${into}${from ? ` ${from}` : ""}` : `Arrives ${from}`;
  }

  return stepKind(n.type).label;
}

/** A stage's name, e.g. "Check commits". */
export function stageName(wf: Workflow, state: string, stage: string): string {
  return wf.states.find((s) => s.id === state)?.stages?.find((x) => x.id === stage)?.name ?? stage;
}

/** Colours for a state's stages, by position. */
export const STAGE_COLORS = ["#f5a524", "#5ab0f0", "#7fd18b", "#c49bff", "#ff8fa3", "#4fd1c5"];

export const stageColor = (wf: Workflow, state: string, stage: string) => {
  const i = wf.states.find((s) => s.id === state)?.stages?.findIndex((x) => x.id === stage) ?? -1;

  return i < 0 ? "#8f8577" : STAGE_COLORS[i % STAGE_COLORS.length]!;
};

/**
 * The stage a node's chain belongs to on the canvas: its trigger's first
 * stage (a trigger limited to several shows in the first); null for chains
 * that apply in the whole state.
 */
/** Whether a node runs in a stage: its chain's trigger is limited to none (every stage) or to that one among others. */
export function runsInStage(wf: Workflow, n: FlowNode, stage: string): boolean {
  const members = component(wf, n.id);
  const trigger = wf.nodes.find((m) => members.has(m.id) && isTrigger(m) && m.stages?.length);

  return !trigger || !!trigger.stages?.includes(stage);
}

export function nodeStage(wf: Workflow, n: FlowNode): string | null {
  const members = component(wf, n.id);
  const trigger = wf.nodes.find((m) => members.has(m.id) && isTrigger(m) && m.stages?.length);
  const stages = wf.states.find((s) => s.id === n.state)?.stages ?? [];
  const first = trigger?.stages?.find((id) => stages.some((s) => s.id === id));

  return first ?? null;
}

/** Height of a stage's header band on the canvas. */
export const BAND_HEAD = 32;

/** A stage's band in its state's box: `top` to `bottom`, in the box's node coordinates. */
export interface StageBand {
  stage: string;
  top: number;
  bottom: number;
}

/**
 * The stage bands of each state with stages, from where its nodes are: each
 * stage's chains below a header, in the stages' order, after the chains for
 * the whole state. Null for a state whose nodes don't sit in that order
 * (arranged by hand), and empty stages get a header only.
 */
export function stageBands(wf: Workflow): Map<string, StageBand[] | null> {
  const out = new Map<string, StageBand[] | null>();

  for (const state of wf.states) {
    const stages = state.stages ?? [];

    if (!stages.length) continue;
    const nodes = wf.nodes.filter((n) => n.state === state.id);
    const of = new Map(nodes.map((n) => [n.id, nodeStage(wf, n)]));
    const whole = nodes.filter((n) => of.get(n.id) === null);
    let cursor = whole.length ? Math.max(...whole.map((n) => n.y)) + NODE_H : -12;
    const bands: StageBand[] = [];
    let ordered = true;

    for (const stage of stages) {
      const mine = nodes.filter((n) => of.get(n.id) === stage.id);

      if (mine.length === 0) {
        bands.push({ stage: stage.id, top: cursor + 12, bottom: cursor + 12 + BAND_HEAD });
        cursor += 12 + BAND_HEAD;
        continue;
      }

      const top = Math.min(...mine.map((n) => n.y)) - BAND_HEAD;
      const bottom = Math.max(...mine.map((n) => n.y)) + NODE_H;

      if (top < cursor) ordered = false;
      bands.push({ stage: stage.id, top, bottom });
      cursor = bottom;
    }

    out.set(state.id, ordered ? bands : null);
  }

  return out;
}

/** A line about the node's settings. */
export function nodeSummary(wf: Workflow, n: FlowNode): string {
  // (The stages a trigger is limited to show as pills on it.)
  return settingsSummary(wf, n);
}

function settingsSummary(wf: Workflow, n: FlowNode): string {
  const firstLine = (s: string) => s.split("\n").find((l) => l.trim()) ?? "";

  switch (n.type) {
    case "button": {
      const to = buttonTarget(wf, n.id);

      return [to ? `→ ${stateName(wf, to)}` : "", n.input ? "asks for input" : "", n.by === "agents" ? "agents only" : n.by === "both" ? "agents too" : ""].filter(Boolean).join(" · ") || "Button";
    }

    case "entered":
      return n.from?.length ? "Task enters the state" : "from any state";
    case "start_session":
      return `${n.role ? `${n.role}: ` : ""}${n.agent ?? shortHarnessName(n.harness)}${n.profile ? ` · ${n.profile}` : ""}${n.model ? ` · ${n.model}` : ""}${n.mode ? ` · ${modeLabel(n.mode)}` : ""}: ${firstLine(n.prompt)}`;
    case "set_mode":
      return `${n.role ? `${n.role} ` : ""}to ${modeLabel(n.mode)}`;
    case "send_prompt":
      return `${n.role ? `to the ${n.role}: ` : ""}${firstLine(n.prompt) || "No prompt yet"}${n.at_most ? ` (at most ${n.at_most}×)` : ""}`;
    case "capture_document":
      return `${n.role ? `the ${n.role}'s answer ` : ""}as “${n.name}”`;
    case "stop_sessions":
      return n.role ? `only the ${n.role}` : "all of the task's agents";
    case "agent_finished":
    case "agent_failed":
    case "agent_waiting":
    case "session_exited":
      return n.role ? `only the ${n.role}` : "any agent of the task";
    case "record_round":
      return `${n.verdict === "approved" ? "approved" : "changes requested"}${n.limit ? ` · limit ${n.limit}` : ""}${n.then ? ` → ${stateName(wf, n.then)}` : ""}`;
    case "ensure_worktree":
      return n.name ? n.name : "task-{{number}}-{{slug}}";
    case "pull_request":
      return n.on.map((e) => prEventLabel[e]).join(", ") || "Nothing yet";
    case "branch":
      return n.on.map((e) => branchEventLabel[e]).join(", ") || "Nothing yet";
    case "waited":
      return `longer than ${waitSpan(n.minutes)}`;
    case "commit":
      return n.message ? firstLine(n.message) : "with the task's title";
    case "push":
      return `to ${n.remote || "origin"}`;
    case "open_pull_request":
      return n.command ? `with ${firstLine(n.command)}` : `on the forge${n.draft ? " · draft" : ""}${n.base ? ` · into ${n.base}` : ""}`;
    case "post_replies":
      return "the replies the user approved";
    case "set_ticket_status":
      return n.status.trim() ? `to “${n.status.trim()}”` : "No status yet";
    case "run_command":
      return firstLine(n.command) || "No command yet";
    case "if":
      return testText(n.value, n.test, n.pattern);
    case "checks_passed":
      return `on the task's branch${n.let_through ? " · lets it through when it can't tell" : ""}`;
    case "require":
      return n.not ? notText(n.value, n.test, n.pattern) : testText(n.value, n.test, n.pattern);
    case "decide":
      return `${n.agent ?? shortHarnessName(n.harness)}${n.model ? ` · ${n.model}` : ""}: ${n.choices.map(choiceTitle).join(" / ")}`;
    case "decide_by_script":
      return `${firstLine(n.command) || "No command yet"} → ${n.choices.map(choiceTitle).join(" / ")}`;
    case "move_to":
      return `→ ${placeName(wf, placeKey(n.to, n.stage))}`;
    case "set_stage":
      return n.label?.trim() ? `→ ${placeName(wf, placeKey(n.state, n.stage))}` : `Stays in ${stateName(wf, n.state)}`;
    default:
      if (isPluginKind(n.type)) return pluginSummary(n);

      return n.label?.trim() ? stepKind(n.type).label : stepKind(n.type).hint;
  }
}

/** What keeps it from saving, each with the node it's about where there is one (to select it). */
export function problemsOf(wf: Workflow): { text: string; node?: string }[] {
  const problems: string[] = [];
  const nodeOf = new Map<string, string>();

  if (!wf.name.trim()) problems.push("The workflow needs a name.");

  if (wf.states.length === 0) problems.push("Add at least one state.");
  const ids = new Set<string>();

  for (const s of wf.states) {
    if (!s.name.trim()) problems.push("Every state needs a name.");

    if (!VALID_ID.test(s.id)) problems.push(`State id “${s.id}” may only use a–z, 0–9, _ and - (at most 40).`);

    if (ids.has(s.id)) problems.push(`Two states have the id “${s.id}”.`);
    ids.add(s.id);
    const stageIds = new Set<string>();

    for (const st of s.stages ?? []) {
      if (!st.name.trim()) problems.push(`Every stage of ${s.name} needs a name.`);

      if (stageIds.has(st.id)) problems.push(`Two stages of ${s.name} have the id “${st.id}”.`);
      stageIds.add(st.id);
    }
  }

  if (wf.states.length && !ids.has(wf.initial)) problems.push("Choose the state new tasks start in.");
  const nids = new Set<string>();

  for (const n of wf.nodes) {
    const before = problems.length;
    // Named by its own name too where it has one: several steps of a kind are told apart.
    const where = `In ${stateName(wf, n.state)}${n.type !== "button" && n.label?.trim() ? `, “${n.label.trim()}”` : ""}`;

    if (!VALID_ID.test(n.id)) problems.push(`Node id “${n.id}” may only use a–z, 0–9, _ and - (at most 40).`);

    if (nids.has(n.id)) problems.push(`Two nodes have the id “${n.id}”.`);
    nids.add(n.id);

    if (n.state !== ANY_STATE && !ids.has(n.state)) problems.push(`A node is in a state that doesn't exist.`);

    if (n.type === "button" && !n.label?.trim()) problems.push(`${where}: a button needs a caption.`);
    const stagesOf = (state: string) => wf.states.find((s) => s.id === state)?.stages?.map((x) => x.id) ?? [];

    const placeExists = (key: string) => {
      const [state, stage] = key.split(":");

      return ids.has(state!) && (stage === undefined || stagesOf(state!).includes(stage));
    };

    if (n.type === "entered" && n.from?.some((f) => !placeExists(f))) problems.push(`${where}: “Task enters the state” waits for a state that doesn't exist.`);

    if (n.stages?.some((st) => !stagesOf(n.state).includes(st))) problems.push(`${where}: it's limited to a stage its state doesn't have.`);

    if (n.type === "set_stage" && !stagesOf(n.state).includes(n.stage)) problems.push(`${where}: “Set the stage” needs a stage of its state.`);

    if (n.type === "move_to" && n.stage && ids.has(n.to) && !stagesOf(n.to).includes(n.stage)) problems.push(`${where}: “Move the task” moves into a stage ${stateName(wf, n.to)} doesn't have.`);

    if ((n.type === "decide" || n.type === "decide_by_script") && choicesProblem(n.choices)) problems.push(`${where}: ${choicesProblem(n.choices)}`);

    if (n.type === "decide" && !n.prompt.trim()) problems.push(`${where}: say what the agent decides.`);

    if (n.type === "decide_by_script" && !n.command.trim()) problems.push(`${where}: “Decide with a script” has no command.`);

    if (n.type === "move_to" && !ids.has(n.to)) problems.push(n.to ? `${where}: “Move the task” moves to “${n.to}”, which isn't a state of it.` : `${where}: “Move the task” needs a state to move to.`);

    if (n.type === "send_prompt" && !n.prompt.trim()) problems.push(`${where}: the prompt to send is empty.`);

    if (n.type === "start_session" && !n.prompt.trim()) problems.push(`${where}: the agent's first prompt is empty.`);

    if (n.type === "capture_document" && !n.name.trim()) problems.push(`${where}: the document to save needs a name.`);

    if (n.type === "waited" && (!Number.isInteger(n.minutes) || n.minutes < 1 || n.minutes > 30 * 1440))
      problems.push(`${where}: “Waiting longer than” waits 1 minute to 30 days.`);

    if (n.type === "pull_request" && n.on.length === 0) problems.push(`${where}: “Pull request activity” listens to nothing.`);

    if (n.type === "branch" && n.on.length === 0) problems.push(`${where}: “Branch activity” listens to nothing.`);

    if (n.type === "open_pull_request" && n.command != null && !n.command.trim()) problems.push(`${where}: the command to open the pull request is empty.`);

    if (n.type === "set_ticket_status" && !n.status.trim()) problems.push(`${where}: “Set the ticket's status” names no status.`);

    if (n.type === "run_command" && !n.command.trim()) problems.push(`${where}: “Run a command” has no command.`);

    if (n.type === "if" && n.test !== "empty" && !n.pattern.trim()) problems.push(`${where}: “If” needs something to look for.`);

    if ((n.type === "run_command" || n.type === "decide_by_script") && n.timeout_minutes != null && (!Number.isInteger(n.timeout_minutes) || n.timeout_minutes < 1 || n.timeout_minutes > 120))
      problems.push(`${where}: a command may run 1 to 120 whole minutes.`);

    for (const text of problems.slice(before)) if (!nodeOf.has(text)) nodeOf.set(text, n.id);
  }

  return [...new Set(problems)].map((text) => ({ text, node: nodeOf.get(text) }));
}

// ---- Graph ------------------------------------------------------------------

function orderKey(wf: Workflow, n: FlowNode): [number, number, number, string] {
  const g = wf.states.findIndex((s) => s.id === n.state);

  return [g < 0 ? wf.states.length : g, n.y, n.x, n.id];
}

function byPosition(wf: Workflow) {
  return (a: FlowNode, b: FlowNode) => {
    const [ka, kb] = [orderKey(wf, a), orderKey(wf, b)];

    return ka[0] - kb[0] || ka[1] - kb[1] || ka[2] - kb[2] || ka[3].localeCompare(kb[3]);
  };
}

/** Node ids reachable from `id`, following edges. */
export function reachable(wf: Workflow, id: string, along: (e: FlowEdge) => boolean = () => true): Set<string> {
  const seen = new Set<string>();
  const stack = [id];

  while (stack.length) {
    const cur = stack.pop()!;

    for (const e of wf.edges) {
      if (e.from === cur && !seen.has(e.to) && along(e)) {
        seen.add(e.to);
        stack.push(e.to);
      }
    }
  }

  return seen;
}

/** The nodes a trigger runs, in the server's order. */
export function chain(wf: Workflow, trigger: string): FlowNode[] {
  const reach = reachable(wf, trigger);
  const incoming = new Map(wf.nodes.map((n) => [n.id, 0]));

  for (const e of wf.edges) incoming.set(e.to, (incoming.get(e.to) ?? 0) + 1);
  const sort = byPosition(wf);
  let ready = wf.nodes.filter((n) => incoming.get(n.id) === 0).sort(sort);
  const out: FlowNode[] = [];

  while (ready.length) {
    const [node, ...rest] = ready;
    ready = rest;
    out.push(node!);

    for (const e of wf.edges.filter((e) => e.from === node!.id)) {
      const c = incoming.get(e.to)! - 1;
      incoming.set(e.to, c);
      const next = wf.nodes.find((n) => n.id === e.to);

      if (c === 0 && next) ready = [...ready, next].sort(sort);
    }
  }

  return out.filter((n) => reach.has(n.id));
}

/** The "task enters the state" triggers of `state` that fire for a task from `from` (any, if undefined). */
/** The stage a task starts in when it enters `state`. */
export const firstStage = (wf: Workflow, state: string): string | null => wf.states.find((s) => s.id === state)?.stages?.[0]?.id ?? null;

/** A trigger that applies to a task in `stage` (one limited to stages, only in those). */
export const inStage = (n: FlowNode, stage: string | null | undefined) => !n.stages?.length || (!!stage && n.stages.includes(stage));

/**
 * The "task entered" triggers for a task arriving in `state` (and `stage`)
 * from `from` (and `fromStage`), as the server runs them: within a state,
 * only those limited to the stage it arrived in.
 */
export function entered(wf: Workflow, state: string, from?: string, stage?: string | null, fromStage?: string | null): FlowNode[] {
  const newState = from === undefined || from !== state;
  const fromPlace = from !== undefined && fromStage ? `${from}:${fromStage}` : undefined;

  return wf.nodes
    .filter((n) => n.type === "entered" && (n.state === state || n.state === ANY_STATE))
    .filter((n) => (stage === undefined ? true : inStage(n, stage)) && (newState || !!n.stages?.length))
    .filter(
      (n) =>
        n.type === "entered" &&
        (from === undefined || !n.from?.length || n.from.includes(from) || (!!fromPlace && n.from.includes(fromPlace))),
    )
    .sort(byPosition(wf));
}

/** What a trigger runs when nothing fails: its chain along every edge but "if it fails" (as the server's). */
export function planned(wf: Workflow, trigger: string): FlowNode[] {
  const reach = reachable(wf, trigger, (e) => e.on !== "failed");

  return chain(wf, trigger).filter((n) => reach.has(n.id));
}

/** The "Move the task" steps a trigger's chain takes when nothing fails. */
const plannedMoves = (wf: Workflow, trigger: string) => planned(wf, trigger).filter((n) => n.type === "move_to");

/**
 * Where a trigger's chain moves the task: only when every way that doesn't
 * fail ends in the same column (an If's Yes and No may lead to different ones).
 */
export function buttonTarget(wf: Workflow, trigger: string): string | undefined {
  const targets = new Set(plannedMoves(wf, trigger).map((n) => (n.type === "move_to" ? n.to : "")));

  return targets.size === 1 && alwaysMoves(wf, trigger) ? [...targets][0] : undefined;
}

/**
 * Whether a node, when nothing fails, always ends in a move (as the server's):
 * an If's Yes and No both lead to one, every other step goes on to one by
 * Then (lines from one outcome run side by side, so one of them is enough).
 */
function alwaysMoves(wf: Workflow, id: string, seen = new Set<string>()): boolean {
  const n = wf.nodes.find((x) => x.id === id);

  if (!n) return false;

  if (n.type === "move_to") return true;

  // A loop back doesn't move by itself.
  if (seen.has(id)) return false;
  seen.add(id);
  const ways: FlowOutcome[] = n.type === "if" ? ["yes", "no"] : isDecision(n) ? n.choices.map((c) => c.name) : ["done"];
  const moves = ways.every((on) => wf.edges.some((e) => e.from === id && e.on === on && alwaysMoves(wf, e.to, seen)));
  seen.delete(id);

  return moves;
}

/** Whether a trigger's chain moves the task to more than one column, by its branches. */
export const movesApart = (wf: Workflow, trigger: string) => plannedMoves(wf, trigger).length > 0 && !buttonTarget(wf, trigger);

/** Points a button at another state: the "Move the task" steps of its chain move there instead. */
/**
 * Where a button's chain ends without moving the task, by Then (or an If's
 * Yes) all along: there a move can go on. Undefined where it branches or moves.
 */
function moveLessEnd(wf: Workflow, button: string): string | undefined {
  if (plannedMoves(wf, button).length) return undefined;
  let at = button;
  const seen = new Set<string>();

  for (;;) {
    if (seen.has(at)) return undefined;
    seen.add(at);
    const node = wf.nodes.find((n) => n.id === at);
    const by = node && outcomesOf(node)[0];
    const next = wf.edges.filter((e) => e.from === at && e.on === by);

    if (next.length === 0) return at;

    if (next.length > 1) return undefined;
    at = next[0]!.to;
  }
}

/** A button that can lead to `to`: one that moves elsewhere, or one whose chain moves nowhere. */
export const canLeadTo = (wf: Workflow, button: string) => !!buttonTarget(wf, button) || !!moveLessEnd(wf, button);

/** The button leads to `to`: its moves go there, or a move is added at the end of its chain. */
export function leadButtonTo(wf: Workflow, button: string, to: string): Workflow {
  if (plannedMoves(wf, button).length) return retargetButton(wf, button, to);
  const end = moveLessEnd(wf, button);
  const at = end && wf.nodes.find((n) => n.id === end);

  if (!at) return wf;
  const added = addNode(wf, at.state, "move_to", end);

  return { ...added.wf, nodes: added.wf.nodes.map((n) => (n.id === added.id && n.type === "move_to" ? { ...n, to } : n)) };
}

/**
 * Puts `state` on a button's way: the button leads there, and when the column it skipped to (`next`)
 * would have no way in left, `state` gets a button of its own on to it (named after it), so the
 * fix doesn't move the gap one column on.
 */
export function routeThrough(wf: Workflow, button: string, state: string, next?: string): Workflow {
  const led = leadButtonTo(wf, button, state);
  const after = next ? led.states.find((s) => s.id === next) : undefined;

  if (!after || isEntered(led, after.id)) return led;
  const pressed = addNode(led, state, "button");
  const withLabel = { ...pressed.wf, nodes: pressed.wf.nodes.map((n) => (n.id === pressed.id && n.type === "button" ? { ...n, label: after.name } : n)) };
  const move = addNode(withLabel, state, "move_to", pressed.id);

  return { ...move.wf, nodes: move.wf.nodes.map((n) => (n.id === move.id && n.type === "move_to" ? { ...n, to: after.id } : n)) };
}

export function retargetButton(wf: Workflow, button: string, to: string): Workflow {
  return plannedMoves(wf, button).reduce((w, move) => (move.type === "move_to" ? updateNode(w, { ...move, to }) : w), wf);
}

/** Whether anything leads into `state`: it's where tasks start, or a step moves tasks there. */
export function isEntered(wf: Workflow, state: string): boolean {
  return wf.initial === state || wf.nodes.some((n) => n.type === "move_to" && n.to === state && n.state !== state);
}

/** The buttons a task in `state` (and `stage`) shows (as the server lists them). */
export function buttons(wf: Workflow, state: string, stage: string | null = null): TaskButton[] {
  return wf.nodes
    .filter((n) => n.type === "button" && (n.state === state || n.state === ANY_STATE) && inStage(n, stage))
    .sort(byPosition(wf))
    .map((n) => {
      const to = buttonTarget(wf, n.id);
      const sets = new Set(planned(wf, n.id).flatMap((s) => (s.type === "set_stage" ? [s.stage] : [])));
      const next = sets.size === 1 ? [...sets][0]! : null;
      // The stage it moves into there, when its move names one.
      const intos = new Set(planned(wf, n.id).flatMap((s) => (s.type === "move_to" ? [s.stage ?? ""] : [])));
      const into = intos.size === 1 ? [...intos][0] || null : null;

      // What the state or stage it leads to starts on arrival belongs to it too.
      const arrival =
        to && to !== state
          ? entered(wf, to, state, into ?? firstStage(wf, to), stage)
          : !to && next && next !== stage
            ? entered(wf, state, state, next, stage)
            : [];

      return {
        id: n.id,
        label: n.label ?? "",
        input: (n.type === "button" && n.input) || null,
        by: n.type === "button" ? n.by : "people",
        steps: [...planned(wf, n.id), ...arrival.flatMap((t) => planned(wf, t.id))].filter((s) => s.type !== "move_to" && s.type !== "set_stage" && s.type !== "if"),
        to: to ?? null,
      };
    });
}

const agentSteps = new Set<string>(["start_session", "send_prompt"]);
const agentTriggers = new Set<string>(["agent_finished", "agent_failed", "agent_waiting", "session_exited"]);
const roleOf = (n: FlowNode): string | null | undefined => ("role" in n ? n.role : undefined);

/**
 * What an agent step leads to without an edge: the triggers that fire when
 * that agent finishes, waits or exits (same role, same state), the buttons an
 * agent may press there, and for a fan out, its parts being done. Drawn as
 * dashed lines; not part of any chain.
 */
export function outcomes(wf: Workflow): { from: string; to: string }[] {
  const out: { from: string; to: string }[] = [];

  for (const s of wf.nodes.filter((n) => agentSteps.has(n.type))) {
    const here = (t: FlowNode) => t.state === s.state || t.state === ANY_STATE || s.state === ANY_STATE;

    for (const t of wf.nodes.filter(here)) {
      const role = roleOf(t);

      const fits = (agentTriggers.has(t.type) && (!role || !roleOf(s) || role === roleOf(s))) || (t.type === "button" && t.by !== "people");

      if (fits) out.push({ from: s.id, to: t.id });
    }
  }

  return out;
}

/**
 * The nodes that go with the selected one: for a move or button, the state
 * it leads to and the chains it starts there; for an arrival, the moves that
 * lead to it; for an agent step, what its agent's outcome triggers (and back).
 */
export interface Related {
  /** The state it leads to. */
  lane?: string;
  nodes: Set<string>;
}

export function related(wf: Workflow, id: string): Related {
  const n = wf.nodes.find((x) => x.id === id);

  if (!n) return { nodes: new Set() };

  if (n.type === "move_to" || n.type === "button") {
    const to = n.type === "move_to" ? n.to : buttonTarget(wf, n.id);

    if (!to || to === n.state) return { nodes: new Set() };
    const from = n.state === ANY_STATE ? undefined : n.state;

    return { lane: to, nodes: new Set(entered(wf, to, from).map((t) => t.id)) };
  }

  if (n.type === "entered") {
    const moves = wf.nodes.filter(
      (m) =>
        m.type === "move_to" &&
        (n.state === ANY_STATE || m.to === n.state) &&
        m.state !== m.to &&
        (!n.from?.length || m.state === ANY_STATE || n.from.includes(m.state)),
    );

    return { nodes: new Set(moves.map((m) => m.id)) };
  }

  // An agent step and what its agent's outcome triggers.
  const links = outcomes(wf).filter((o) => o.from === id || o.to === id);

  return { nodes: new Set(links.map((o) => (o.from === id ? o.to : o.from))) };
}

/**
 * How a node can end, so which edges may leave it: a trigger fires, an If
 * says yes or no, a step does its part (or fails, when it can), and nothing
 * follows a move but its failure.
 */
export function outcomesOf(n: Step): FlowOutcome[] {
  if (isTrigger(n)) return ["done"];

  if (n.type === "if") return ["yes", "no"];

  if (isDecision(n)) return [...n.choices.map((c) => c.name), "failed"];

  // A move goes on only when the gates of where it goes refuse.
  if (n.type === "move_to") return ["failed"];

  // A gate isn't wired: it guards its state.
  if (isGate(n)) return [];

  // Only a step whose kind says it can fail has "If it fails" (the server's `can_fail`).
  return canFail(n.type) ? ["done", "failed"] : ["done"];
}

type Decision = Extract<Step, { type: "decide" | "decide_by_script" }>;

/** A step that picks one of its ways. */
export const isDecision = <T extends Step>(n: T): n is Extract<T, Decision> => n.type === "decide" || n.type === "decide_by_script";

/** A way's caption: its label, else its name in words. */
export const choiceTitle = (c: DecisionChoice) => c.label?.trim() || wayWords(c.name);

/** How a node ended, in words: a decision's way by its caption, else "Then", "If it fails", … */
export function wayLabel(n: Step, on: FlowOutcome): string {
  const c = isDecision(n) ? n.choices.find((x) => x.name === on) : undefined;

  return c ? choiceTitle(c) : outcomeLabel(on);
}

const RESERVED_WAYS = ["done", "failed", "yes", "no"];

/** What's wrong with a decision's ways, if anything (as the server checks them). */
export function choicesProblem(choices: DecisionChoice[]): string | null {
  if (choices.length < 2) return "a decision needs at least two ways.";

  if (choices.length > 8) return "a decision has at most 8 ways.";
  const seen = new Set<string>();

  for (const c of choices) {
    if (!VALID_ID.test(c.name)) return `the way “${c.name}” may only use a–z, 0–9, _ and - (at most 40).`;

    if (RESERVED_WAYS.includes(c.name)) return `a way can't be called “${c.name}”.`;

    if (seen.has(c.name)) return `two ways are called “${c.name}”.`;
    seen.add(c.name);
  }

  return null;
}

/** A way's name from its caption ("Skip review" → "skip_review"), unique among the node's. */
export function wayName(caption: string, taken: string[]): string {
  const id = uniqueId(caption, [...taken, ...RESERVED_WAYS]);

  return id === "state" ? uniqueId("way", taken) : id;
}

/**
 * The decision with its ways replaced: connections follow a way renamed (by
 * position), and go with one removed.
 */
export function setChoices(wf: Workflow, id: string, choices: DecisionChoice[]): Workflow {
  const n = wf.nodes.find((x) => x.id === id);

  if (!n || !isDecision(n)) return wf;
  const renamed = new Map(n.choices.flatMap((c, i) => (choices[i] && choices[i].name !== c.name && choices.length === n.choices.length ? [[c.name, choices[i].name]] : [])));
  const edges = wf.edges.map((e) => (e.from === id && renamed.has(e.on) ? makeEdge(e.from, e.to, renamed.get(e.on)) : e));

  // SAFETY: the same node with other ways.
  return updateNode({ ...wf, edges }, { ...n, choices } as FlowNode);
}

/** An If's test in words: "{{output}} contains “FAIL”". */
export function testText(value: string, test: FlowTest, pattern: string): string {
  const what = value.trim() || "{{output}}";

  return test === "empty" ? `${what} is empty` : `${what} ${test === "matches" ? "matches" : "contains"} “${pattern}”`;
}

/** A test that must not hold, in words: "{{doc.summary}} isn't empty". */
function notText(value: string, test: FlowTest, pattern: string): string {
  const what = value.trim() || "{{output}}";

  return test === "empty" ? `${what} isn't empty` : `${what} doesn't ${test === "matches" ? "match" : "contain"} “${pattern}”`;
}

const OUTCOME_NAMES = { done: "done (Then)", failed: "failed (If it fails)", yes: "yes", no: "no" } satisfies Partial<Record<FlowOutcome, string>>;

const outcomeName = (o: FlowOutcome): string => Object.entries(OUTCOME_NAMES).find(([k]) => k === o)?.[1] ?? o;

/**
 * What is wrong with the connections, in words: one into or out of a node
 * that isn't there, or going on by an outcome its node doesn't have. For
 * definitions pasted as JSON, whose lines the canvas would otherwise drop.
 */
export function edgeProblems(wf: Workflow): string[] {
  const byId = new Map(wf.nodes.map((n) => [n.id, n]));

  return wf.edges.flatMap((e, i) => {
    const from = byId.get(e.from);
    const what = `Connection ${i + 1} (${e.from} → ${e.to})`;

    if (!from || !byId.has(e.to)) return [`${what} connects a node that isn't there.`];
    const can = outcomesOf(from);
    const on = e.on;

    if (can.includes(on)) return [];
    const options = can.length ? `it can go on by ${can.map((o) => `“${outcomeName(o)}”`).join(" or ")}` : "nothing goes on after it";

    return [`${what}: “${String(on)}” isn't how “${nodeTitle(wf, from)}” can end; ${options}.`];
  });
}

export const makeEdge = (from: string, to: string, on: FlowOutcome = "done"): FlowEdge => ({ from, to, on });

/**
 * Whether an edge from → to is allowed (by `on`): within one state, not
 * after a move, not into a trigger, an outcome the node has, no duplicate,
 * no cycle.
 */
/** Why a line from `from` can't go to `to`, said where a drag ends on it; null when it can. */
export function connectProblem(wf: Workflow, from: string, to: string, on: FlowOutcome = "done"): string | null {
  if (canConnect(wf, from, to, on)) return null;
  const source = wf.nodes.find((n) => n.id === from);
  const target = wf.nodes.find((n) => n.id === to);

  if (!source || !target || from === to) return null;

  if (isTrigger(target)) return "Nothing leads into a trigger: it starts a chain.";

  if (source.state !== target.state) return "A chain stays in its state: lines join nodes of the same lane.";

  if (wf.edges.some((e) => e.from === from && e.to === to)) return "They're connected already.";

  if (reachable(wf, to).has(from)) return "That one comes before it: a chain doesn't loop back.";

  return null;
}

export function canConnect(wf: Workflow, from: string, to: string, on: FlowOutcome = "done"): boolean {
  const source = wf.nodes.find((n) => n.id === from);
  const target = wf.nodes.find((n) => n.id === to);

  if (!source || !target || from === to || isTrigger(target)) return false;

  if (source.type === "move_to" || source.state !== target.state) return false;

  if (!outcomesOf(source).includes(on)) return false;

  if (wf.edges.some((e) => e.from === from && e.to === to)) return false;

  return !reachable(wf, to).has(from);
}

/** Nodes nothing leads to, so they never run (triggers excepted). */
export function unconnected(wf: Workflow): Set<string> {
  const targets = new Set(wf.edges.map((e) => e.to));

  return new Set(wf.nodes.filter((n) => !isTrigger(n) && !isGate(n) && !targets.has(n.id)).map((n) => n.id));
}

/** The node and everything connected to it, in either direction. */
export function component(wf: Workflow, id: string): Set<string> {
  const seen = new Set([id]);
  const stack = [id];

  while (stack.length) {
    const cur = stack.pop()!;

    for (const e of wf.edges) {
      const other = e.from === cur ? e.to : e.to === cur ? e.from : null;

      if (other && !seen.has(other)) {
        seen.add(other);
        stack.push(other);
      }
    }
  }

  return seen;
}

export const isConnected = (wf: Workflow, id: string) => wf.edges.some((e) => e.from === id || e.to === id);

/**
 * Places the nodes of each state in rows of `columns`: each chain starts a
 * row of its own, in run order, each node right of the one before; a chain
 * longer than a row wraps onto the next.
 */
export function autoLayout(wf: Workflow, columns: number): Workflow {
  const order = chainOrder(wf);
  const pos = new Map<string, { x: number; y: number }>();

  for (const state of [...wf.states.map((s) => s.id), ANY_STATE]) {
    const stages = wf.states.find((s) => s.id === state)?.stages ?? [];
    // The chains for the whole state first, then each stage's below its header.
    const bands: (string | null)[] = [null, ...stages.map((s) => s.id)];
    // Where the next row goes.
    let next = 0;

    for (const band of bands) {
      const inBand = order.filter((n) => n.state === state && (stages.length ? nodeStage(wf, n) === band : band === null));

      if (band !== null) next += BAND_HEAD + 12;
      const done = new Set<string>();

      for (const n of inBand) {
        if (done.has(n.id)) continue;
        const members = inBand.filter((x) => component(wf, n.id).has(x.id));

        for (const m of members) done.add(m.id);

        // Branches: a tree, each outcome after the first on a row of its own.
        if (members.some((m) => wf.edges.filter((e) => e.from === m.id).length > 1)) {
          const placed = branchLayout(wf, members);

          for (const [id, { col, row }] of placed) pos.set(id, { x: col * COLUMN, y: next + row * ROW });
          next += (Math.max(...[...placed.values()].map((p) => p.row)) + 1) * ROW;
          continue;
        }

        let col = 0;

        for (const m of members) {
          if (col >= columns) [col, next] = [0, next + ROW];
          pos.set(m.id, { x: col * COLUMN, y: next });
          col++;
        }

        next += ROW;
      }
    }
  }

  return { ...wf, nodes: wf.nodes.map((n) => ({ ...n, ...pos.get(n.id) })) };
}

const OUTCOME_ORDER: FlowOutcome[] = ["done", "yes", "no", "failed"];

/** Where an edge's outcome comes among its node's: then, yes, no, a decision's ways in order, if it fails last. */
function outcomeRank(wf: Workflow, e: FlowEdge): number {
  const on = e.on;
  const i = OUTCOME_ORDER.indexOf(on);

  if (i >= 0) return i;
  const n = wf.nodes.find((x) => x.id === e.from);

  return 2.5 + (n && isDecision(n) ? n.choices.findIndex((c) => c.name === on) : 0) / 10;
}

/**
 * Columns and rows for a chain that branches (`members` in run order): a
 * node one column right of the furthest node before it; the first way on
 * (Then, Yes) stays in its node's row, every other starts a row below.
 */
function branchLayout(wf: Workflow, members: FlowNode[]): Map<string, { col: number; row: number }> {
  const at = new Map<string, { col: number; row: number }>();
  const taken = new Set<string>();
  // The rows whose next column a node already continues.
  const continued = new Set<string>();
  let rows = 0;

  const place = (id: string, col: number, row: number) => {
    at.set(id, { col, row });
    taken.add(`${col}:${row}`);
  };

  for (const m of members) {
    const into = wf.edges.filter((e) => e.to === m.id && at.has(e.from));

    if (!into.length) {
      place(m.id, 0, rows++);
      continue;
    }

    const col = Math.max(...into.map((e) => at.get(e.from)!.col)) + 1;

    // The first way on of a node before it keeps that node's row, if free.
    const stay = into
      .filter((e) => {
        const firstOut = wf.edges.filter((x) => x.from === e.from).sort((x, y) => outcomeRank(wf, x) - outcomeRank(wf, y))[0];

        return firstOut === e && !continued.has(e.from);
      })
      .map((e) => at.get(e.from)!.row)
      .find((row) => !taken.has(`${col}:${row}`));

    for (const e of into) continued.add(e.from);
    place(m.id, col, stay ?? rows++);
  }

  return at;
}

/** All nodes: chains by their first node's position, each in run order. */
function chainOrder(wf: Workflow): FlowNode[] {
  const sort = byPosition(wf);
  const incoming = new Map(wf.nodes.map((n) => [n.id, 0]));

  for (const e of wf.edges) incoming.set(e.to, (incoming.get(e.to) ?? 0) + 1);
  const out: FlowNode[] = [];
  const seen = new Set<string>();

  for (const root of wf.nodes.filter((n) => incoming.get(n.id) === 0).sort(sort)) {
    if (seen.has(root.id)) continue;

    for (const n of [root, ...chain(wf, root.id)]) {
      if (!seen.has(n.id)) {
        seen.add(n.id);
        out.push(n);
      }
    }
  }

  return out;
}

/** The workflow without node positions, to compare drafts in auto layout. */
export function withoutPositions(wf: Workflow): Workflow {
  return { ...wf, nodes: wf.nodes.map((n) => ({ ...n, x: 0, y: 0 })) };
}

// ---- Edits ------------------------------------------------------------------

/** A new state, at the end or at index `at`. */
export function addState(wf: Workflow, name: string, at = wf.states.length): Workflow {
  const id = uniqueId(
    name,
    wf.states.map((s) => s.id),
  );

  const states = [...wf.states];

  states.splice(at, 0, { id, name });

  return { ...wf, states, initial: wf.states.length ? wf.initial : id };
}

/** Replaces a state's stages; triggers lose the stages that are gone. */
export function setStages(wf: Workflow, state: string, stages: WorkflowStage[]): Workflow {
  const ids = new Set(stages.map((s) => s.id));

  return {
    ...wf,
    states: wf.states.map((s) => (s.id === state ? { ...s, stages } : s)),
    nodes: wf.nodes.map((n) => (n.state === state && n.stages?.length ? { ...n, stages: n.stages.filter((x) => ids.has(x)) } : n)),
  };
}

export function renameState(wf: Workflow, id: string, name: string): Workflow {
  return { ...wf, states: wf.states.map((s) => (s.id === id ? { ...s, name } : s)) };
}

export function moveState(wf: Workflow, id: string, by: -1 | 1): Workflow {
  const i = wf.states.findIndex((s) => s.id === id);
  const j = i + by;

  if (i < 0 || j < 0 || j >= wf.states.length) return wf;
  const states = [...wf.states];
  [states[i], states[j]] = [states[j]!, states[i]!];

  return { ...wf, states };
}

/** The next free row of a state, for a new node. */
export function freeRow(wf: Workflow, state: string): number {
  const ys = wf.nodes.filter((n) => n.state === state).map((n) => n.y);

  return ys.length ? Math.max(...ys) + ROW : 0;
}

/** Adds a node; with `after`, right of that node and connected to it. */
/** A workflow with a node added, and the node's id. */
export interface Added {
  wf: Workflow;
  id: string;
}

export function addNode(wf: Workflow, state: string, type: NodeKind, after?: string, on?: FlowOutcome): Added {
  const prev = after ? wf.nodes.find((n) => n.id === after) : undefined;

  const id = uniqueId(
    type,
    wf.nodes.map((n) => n.id),
  );

  const step = newStep(type, wf, prev?.state ?? state);
  let x = prev ? prev.x + COLUMN : isTrigger(step) ? 0 : COLUMN;
  let y = prev ? prev.y : freeRow(wf, state);
  const at = prev?.state ?? state;

  // Don't stack on an existing node.
  while (wf.nodes.some((n) => n.state === at && Math.abs(n.x - x) < NODE_W && Math.abs(n.y - y) < NODE_H)) y += ROW;

  if (x < 0) x = 0;
  // SAFETY: a step with an id, its state and a position is a node.
  const node = { ...step, id, state: at, x, y } as FlowNode;

  if (node.type === "button") node.label = "New button";
  // By the outcome asked for, else the node's first ("then", or an If's "yes").
  const by = prev && (on ?? outcomesOf(prev)[0]);
  const edges = prev && by && !isTrigger(step) && outcomesOf(prev).includes(by) ? [...wf.edges, makeEdge(prev.id, id, by)] : wf.edges;

  return { wf: { ...wf, nodes: [...wf.nodes, node], edges }, id };
}

/** Moves a node to another state, together with the chain it's part of. */
export function setNodeState(wf: Workflow, id: string, state: string): Workflow {
  const members = component(wf, id);
  const row = freeRow(wf, state);
  const top = Math.min(...wf.nodes.filter((n) => members.has(n.id)).map((n) => n.y));

  return {
    ...wf,
    nodes: wf.nodes.map((n) => (members.has(n.id) ? { ...n, state, y: n.y - top + row } : n)),
  };
}

/** Adds a node between two connected ones. */
export function insertBetween(wf: Workflow, from: string, to: string, type: NodeKind): Added {
  const target = wf.nodes.find((n) => n.id === to)!;

  const id = uniqueId(
    type,
    wf.nodes.map((n) => n.id),
  );

  // SAFETY: a step with an id, its state and a position is a node.
  const node = { ...newStep(type, wf, target.state), id, state: target.state, x: target.x, y: target.y } as FlowNode;
  // Make room: the target and what follows it shift right.
  const after = new Set([to, ...reachable(wf, to)]);
  const nodes = wf.nodes.map((n) => (after.has(n.id) && n.y === target.y ? { ...n, x: n.x + COLUMN } : n));
  // The new node takes the edge's place; it goes on by its first outcome.
  const old = wf.edges.find((e) => e.from === from && e.to === to);
  const first = outcomesOf(node)[0];
  const edges = [...wf.edges.filter((e) => e !== old), makeEdge(from, id, old ? old.on : "done"), ...(first ? [makeEdge(id, to, first)] : [])];

  return { wf: { ...wf, nodes: [...nodes, node], edges }, id };
}

export function updateNode(wf: Workflow, node: FlowNode): Workflow {
  let edges = wf.edges;

  // A node that became a trigger can't have incoming edges.
  if (isTrigger(node)) edges = edges.filter((e) => e.to !== node.id);

  // Only the outcomes it has: nothing follows a move, an If goes on by yes or no.
  edges = edges.filter((e) => e.from !== node.id || outcomesOf(node).includes(e.on));

  return { ...wf, nodes: wf.nodes.map((n) => (n.id === node.id ? node : n)), edges };
}

/**
 * Turns a node into another kind of its group, with that kind's settings: it
 * keeps its place, name and the connections its new kind can still have.
 */
export function replaceKind(wf: Workflow, id: string, type: NodeKind): Workflow {
  const n = wf.nodes.find((x) => x.id === id);

  if (!n) return wf;
  // SAFETY: a step with an id, its state and a position is a node.
  const node = { ...newStep(type, wf, n.state), id: n.id, state: n.state, x: n.x, y: n.y } as FlowNode;

  if (n.label) node.label = n.label;
  else if (type === "button") node.label = "New button";

  if (n.stages?.length && isTrigger(node)) node.stages = n.stages;
  // An If's Yes and No go on as Then and If it fails, and back.
  const outs = outcomesOf(node);

  const edges = wf.edges.map((e) => {
    const on = e.from === id ? carriedOutcome(e.on, outs) : null;

    return on ? makeEdge(e.from, e.to, on) : e;
  });

  return updateNode({ ...wf, edges }, node);
}

/**
 * Removes steps. A step in the middle of a chain is bridged: what led to it leads to the one step
 * it led to (as it was reached: Then, If it fails, Yes, No), so the rest isn't left unconnected.
 * A step that led to several (an If's Yes and No) leaves them loose, marked "not connected".
 */
export function deleteNodes(wf: Workflow, ids: string[]): Workflow {
  let next = wf;

  for (const id of ids) {
    const into = next.edges.filter((e) => e.to === id && e.from !== id);
    const onward = [...new Set(next.edges.filter((e) => e.from === id && e.to !== id).map((e) => e.to))];
    const rest = { ...next, nodes: next.nodes.filter((n) => n.id !== id), edges: next.edges.filter((e) => e.from !== id && e.to !== id) };
    const to = onward.length === 1 ? onward[0]! : null;

    next = to ? into.reduce((acc, e) => connect(acc, e.from, to, e.on), rest) : rest;
  }

  return next;
}

export function connect(wf: Workflow, from: string, to: string, on: FlowOutcome = "done"): Workflow {
  return canConnect(wf, from, to, on) ? { ...wf, edges: [...wf.edges, makeEdge(from, to, on)] } : wf;
}

export function disconnect(wf: Workflow, from: string, to: string): Workflow {
  return { ...wf, edges: wf.edges.filter((e) => !(e.from === from && e.to === to)) };
}

/** JSON with sorted keys and without empty optionals, to compare drafts. */
export function canonical(wf: Workflow): string {
  return JSON.stringify(wf, (_, v: JsonValue | undefined) => {
    const object = jsonObject(v);

    return object ? Object.fromEntries(Object.entries(object).flatMap((e) => (e[1] === null ? [] : [e])).sort(([a], [b]) => a.localeCompare(b))) : v;
  });
}


/** A place on the board: a state, or a stage of one (`state:stage`). */
export const placeKey = (state: string, stage?: string | null) => (stage ? `${state}:${stage}` : state);

/** "Pull request", or "Pull request · Check commits". */
export function placeName(wf: Workflow, key: string): string {
  const [state, stage] = key.split(":");
  const s = wf.states.find((x) => x.id === state);
  const st = s?.stages?.find((x) => x.id === stage);

  return st ? `${s!.name} · ${st.name}` : (s?.name ?? key);
}
