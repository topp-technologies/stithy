import type { CSSProperties } from "react";

import type { FlowOutcome } from "./gen";

/** The outcomes every flow has; any other is the name of a decision's way. */
type Builtin = "done" | "failed" | "yes" | "no";

const BUILTIN: readonly string[] = ["done", "failed", "yes", "no"];

const isBuiltin = (o: FlowOutcome): o is Builtin => BUILTIN.includes(o);

/** A way's name in words: "skip_review" → "Skip review". */
export const wayWords = (name: string) => {
  const words = name.replace(/[_-]+/g, " ").trim();

  return words.charAt(0).toUpperCase() + words.slice(1);
};

/** "Then", "If it fails", "Yes", "No", or a decision's way: how a node ended, the same in workflows and automations. */
export function outcomeLabel(o: FlowOutcome): string {
  if (!isBuiltin(o)) return wayWords(o);

  return o === "failed" ? "If it fails" : o === "yes" ? "Yes" : o === "no" ? "No" : "Then";
}

const TONES: Record<Builtin, string> = {
  done: "#8f8577",
  failed: "#e5534b",
  yes: "#3fb27f",
  no: "#6f8fc9",
};

/** Colours of a decision's ways, picked by name so a way keeps its colour. */
const WAY_TONES = ["#d9a441", "#5ab0f0", "#b98be8", "#4fd1c5", "#ff8fa3", "#9fc95a"];

/** The outcome's line colour: a failure red, a yes green, a no blue, each way of a decision its own (all solid: a dashed line is one drawn for you). */
export function outcomeTone(o: FlowOutcome): string {
  if (isBuiltin(o)) return TONES[o];
  let h = 0;

  for (const c of o) h = (h * 31 + c.charCodeAt(0)) % 9973;

  return WAY_TONES[h % WAY_TONES.length]!;
}

/** A connection circle's id on the canvas: the outcome, or `way:<name>` for a decision's way (so none clashes with another handle). */
export const handleId = (o: FlowOutcome) => (isBuiltin(o) ? o : `way:${o}`);

/** The outcome a connection circle stands for; "then" for none. */
export function handleOutcome(handle: string | null | undefined): FlowOutcome {
  if (handle?.startsWith("way:")) return handle.slice(4);

  return handle === "failed" || handle === "yes" || handle === "no" ? handle : "done";
}

/** Where an outcome's handle sits on a node's right side. */
export const handleTop = (count: number, i: number) => (count === 1 ? "50%" : `${((i + 1) * 100) / (count + 1)}%`);

/** As a line's label, the same words as its circle: none for "then". */
export const edgeWord = (o: FlowOutcome) => (o === "done" ? "" : outcomeLabel(o));

/**
 * Where a line's label sits: on the line just after the circle it leaves,
 * so two lines into the same step, or a short one, never stack their labels.
 */
export const edgeLabelAt = (sourceX: number, sourceY: number): CSSProperties => ({ transform: `translate(0, -50%) translate(${sourceX + 10}px, ${sourceY}px)` });

/** A connection circle's size; its colours come from `handleLook`. */
export const handleClass = "!size-3 !border-2";

/** A connection circle: filled in its colour when something is connected, a hollow ring in that colour when free. */
export function handleLook(tone: string, connected: boolean): CSSProperties {
  // The same outer size either way: a filled one's border is its own colour.
  return connected ? { background: tone, borderColor: tone } : { background: "var(--color-panel)", borderColor: tone };
}

/** The key under which a node's incoming connection is noted in a canvas's `wired` set. */
export const intoKey = (id: string) => `into|${id}`;

/** An If's Yes and No as a step's Then and If it fails, and back. */
const counterpart: Record<Builtin, Builtin> = { yes: "done", no: "failed", done: "yes", failed: "no" };

/**
 * The outcome a connection goes on by once its node became another kind
 * (`outs`, the kind's outcomes): the same, or its counterpart; none if it has neither.
 */
export function carriedOutcome(on: FlowOutcome, outs: FlowOutcome[]): FlowOutcome | null {
  if (outs.includes(on)) return on;

  const other = isBuiltin(on) ? counterpart[on] : null;

  return other && outs.includes(other) ? other : null;
}
