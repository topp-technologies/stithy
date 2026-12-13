// What automations' views get from the plugin (plugins/automations/src/views.rs
// says the same in Rust).

import type { Flow, FlowOutcome } from "../../api";

/** How a run went. */
export type RunState = "running" | "succeeded" | "failed" | "skipped" | "approval" | "declined";

/** What other plugins say about an automation: their options, by key. */
export type AutomationOptions = Record<string, string | number | boolean | null | undefined>;

/** An automation, as the page shows it. */
export interface Automation {
  id: string;
  project_id: string;
  name: string;
  enabled: boolean;
  flow: Flow;
  /** Who made it (`user:<name>`). */
  created_by: string;
  created_at: number;
  updated_at: number;
  /** When a schedule runs next (unix seconds), while it's on. */
  next_run: number | null;
  /** The time zone its schedules run in (with a schedule only). */
  zone: string | null;
  /** Each step's text with its placeholders filled in as of now, by node id. */
  examples: Record<string, string>;
  /** Its latest run. */
  last_run: AutomationRun | null;
  /** The person may change it: the project's managers and its author. */
  can_change: boolean;
  /** Whose account it runs as. */
  runs_as: string | null;
  options: AutomationOptions | null;
  /** What other plugins add to it. */
  panels?: Panel[];
}

/** What another plugin adds to an automation. */
export interface Panel {
  title: string;
  text: string;
  link?: string | null;
  /** On the page itself, a link is a button in the bar: its icon (stithy.d.ts's names). */
  icon?: string | null;
}

/** A saved automation; a new webhook's token, which is shown this once. */
export interface AutomationSaved {
  automation: Automation;
  token: string | null;
}

/** A run, as the history shows it. */
export interface AutomationRun {
  id: string;
  /** What started it, e.g. "Schedule" or "Run now by ann". */
  cause: string;
  state: RunState;
  started_at: number;
  ended_at: number | null;
  task_id: string | null;
  session_id: string | null;
  log: string | null;
  error: string | null;
  cost_usd: number | null;
  trigger_node: string | null;
  input: string | null;
  steps: AutomationStep[];
}

/** A step of a run: one node, run once. */
export interface AutomationStep {
  id: string;
  node_id: string;
  /** The node's name as the flow has it now. */
  label: string;
  /** How it ended; none while it runs. */
  outcome: FlowOutcome | null;
  started_at: number;
  ended_at: number | null;
  task_id: string | null;
  session_id: string | null;
  output: string | null;
  log: string | null;
  error: string | null;
  cost_usd: number | null;
}

/** What the editor sends. */
export interface SaveAutomation {
  name: string;
  enabled: boolean;
  flow: Flow;
  options?: AutomationOptions;
}

/** An automation the assistant proposed, waiting for a person to open it in the editor and save it. */
export interface AutomationProposal {
  /** The automation it changes; none: a new one. */
  automation_id?: string | null;
  name: string;
  flow: Flow;
  /** What it does and why, in the proposer's words. */
  summary: string;
  /** The session that proposed it. */
  session_id?: string | null;
  created_at: number;
}

/** An option another plugin adds to the editor. */
export interface OptionField {
  key: string;
  label: string;
  hint?: string;
  type: "text" | "number" | "bool" | "person";
  choices?: { value: string; label: string }[];
}
