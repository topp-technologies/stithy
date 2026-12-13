// What knowledge's views get from the plugin (plugins/knowledge/src/model.rs
// and views.rs say the same in Rust).

import type { Label } from "../../api";

export type { Label };

export type KnowledgeState = "proposed" | "accepted" | "rejected" | "superseded";

/** What kind of place a fact came from. */
export type SourceKind = "code" | "url" | "issue" | "file" | "answer" | "mcp" | "person" | "entry";

/** Whether a source still says what it said when the fact was written. */
export type SourceCheck = "unchecked" | "fresh" | "changed" | "gone";

/** An MCP tool call as an agent made it. */
export interface McpCall {
  server: string;
  tool: string;
  /** The arguments, as JSON. */
  args: string;
}

/** Where a fact came from. */
export interface KnowledgeSource {
  kind: SourceKind;
  /** A path with its lines, an issue key, a page's title, the question answered, the MCP tool. */
  reference: string;
  url?: string;
  /** The commit the code was read at. */
  commit?: string;
  /** The words the fact rests on, short. */
  quote?: string;
  check: SourceCheck;
  checked_at?: number;
  /** The commit code was compared against at the last check. */
  checked_commit?: string;
  mcp?: McpCall;
  /** Why the last check couldn't look. */
  note?: string;
}

/** Someone says an entry is wrong: against another entry, or a source. */
export interface Dispute {
  id: string;
  knowledge_id: string;
  number: number;
  against_id: string | null;
  against_number: number | null;
  source: KnowledgeSource | null;
  reason: string;
  /** `user:<name>` or `agent:#<number>`. */
  raised_by: string;
  created_at: number;
  resolved: boolean;
  resolution: string | null;
  resolved_by: string | null;
  resolved_at: number | null;
}

/** How a person settles a dispute. */
export type Settle = "keep_disputed" | "keep_other" | "keep_both" | "end_disputed";

/** One fact a project knows. */
export interface Knowledge {
  id: string;
  project_id: string;
  /** K12: how agents and people refer to it. */
  number: number;
  title: string;
  /** The fact, in a few sentences (Markdown). */
  body: string;
  category: string;
  tags: string[];
  topic: string | null;
  label: Label;
  state: KnowledgeState;
  sources: KnowledgeSource[];
  /** Open disputes about it (either side). */
  disputes: Dispute[];
  task_id: string | null;
  author: string;
  session_id: string | null;
  model: string | null;
  replaces: string | null;
  superseded_by: string | null;
  reviewed_by: string | null;
  reviewed_at: number | null;
  created_at: number;
  updated_at: number;
  uses: number;
  last_used_at: number | null;
  ended_at: number | null;
  /** What other plugins add to it (who sees it, where it is shared), in a list. */
  panels?: Panel[];
}

/** A view of another plugin's (of the place dialog) that a line or button opens in Stithy's dialog. */
export interface PanelOpen {
  plugin: string;
  view: string;
  at?: string | null;
  title?: string | null;
}

/** What another plugin adds to an entry: a line (a title and its text) or a button, either leading somewhere. */
export interface Panel {
  title?: string;
  text?: string;
  /** A button's words ("Who sees it…"). */
  button?: string;
  /** A path in Stithy (another plugin's page). */
  link?: string;
  open?: PanelOpen;
}

/** A filter another plugin offers beside the states ("Limited or shared"). */
export interface PluginFilter {
  /** `<plugin>/<id>`, as the list's `only`. */
  key: string;
  name: string;
  count: number;
}

/** How a project's knowledge is written and handed to agents. */
export interface KnowledgeSettings {
  guidelines: string;
  categories: string[];
  /** The longest body an agent may propose, in characters. */
  max_chars: number;
  /** What the list at an agent's start may take, in tokens. */
  index_tokens: number;
  default_label: Label;
  /** MCP tools Stithy may call again to check a source (`server/tool`). */
  mcp_safe: string[];
}

/** An entry as people write or change it. */
export interface KnowledgeInput {
  title: string;
  body: string;
  category: string;
  tags: string[];
  topic?: string;
  label?: Label;
  sources: KnowledgeSource[];
}

/** The entries a filter asks for, and how many wait for review. */
export interface KnowledgeList {
  entries: Knowledge[];
  to_review: number;
  out_of_date: number;
  disputed: number;
  topics: string[];
  settings: KnowledgeSettings;
  can_manage: boolean;
  can_review: boolean;
  /** The most open label an entry may have here. */
  min_label: Label;
  /** What other plugins add to the entries, by entry id. */
  panels: Record<string, Panel[]>;
  filters: PluginFilter[];
}

/** One line of a change. */
export type DiffLine = { op: "same"; text: string } | { op: "removed"; text: string } | { op: "added"; text: string } | { op: "gap"; text: string };

/** Something an agent read, as a source it could cite. */
export interface Seen {
  kind: SourceKind;
  reference: string;
  url?: string;
  times: number;
}

/** An entry whose cited code a task changed. */
export interface BranchChange {
  number: number;
  title: string;
  reference: string;
  gone: boolean;
  diff: DiffLine[];
}

export interface BranchCheck {
  branch: string | null;
  base: string | null;
  changes: BranchChange[];
}

export interface SourceChange {
  lines: DiffLine[];
}

export interface McpToolUse {
  server: string;
  tool: string;
  sources: number;
  /** Its server is in the project's .mcp.json. */
  known: boolean;
}

export interface McpTools {
  servers: string[];
  error?: string;
  used: McpToolUse[];
}

export interface McpTool {
  name: string;
  read_only: boolean;
}

export interface McpServerTools {
  tools: McpTool[];
  error?: string;
}

export interface Review {
  ids: string[];
  accept: boolean;
}

export interface NewDispute {
  against?: number;
  reason: string;
}

export interface SettleDispute {
  how: Settle;
  note?: string;
}
