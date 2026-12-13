import type { FlowContext, KindInfo, Step } from "./gen";

/**
 * The kinds of node the server has (`GET /flow-kinds`), kept here by
 * `flowKindsQuery`, which the app loads before it shows a page: what each is
 * called, what it does, where it may be used. They don't change while the
 * server runs.
 */
let kinds: KindInfo[] = [];

let byId = new Map<string, KindInfo>();

export function setFlowKinds(list: KindInfo[]) {
  kinds = list;
  byId = new Map(list.map((k) => [k.id, k]));
}

/** The kinds a workflow (`task`) or an automation (`project`) may use, in the add menu's order. */
export function flowKinds(context?: FlowContext): KindInfo[] {
  return context ? kinds.filter((k) => k.contexts.includes(context)) : kinds;
}

export function kindInfo(kind: string): KindInfo | undefined {
  return byId.get(kind);
}

/** A step that can fail, so it has "If it fails": as its kind says; a plugin's kind that isn't running here keeps it. */
export const canFail = (kind: string) => byId.get(kind)?.can_fail ?? kind.includes("/");

/** What a kind is called: "Start an agent". */
export function kindLabel(kind: string): string {
  return byId.get(kind)?.label ?? kind;
}

export const isTriggerKind = (kind: string) => byId.get(kind)?.group === "trigger";

/** The triggers only an automation has. */
export type ProjectTrigger = Extract<Step, { type: "schedule" | "issue" | "branch_pushed" | "webhook" | "manual" | "checks" | "finished" | "tag" }>;

/** The steps an automation may use. */
export type ProjectAction = Extract<Step, { type: "start_session" | "create_task" | "run_command" | "if" | "ask_assistant" }>;
