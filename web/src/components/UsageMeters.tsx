import { useId } from "react";
import clsx from "clsx";
import { Info } from "lucide-react";

import type { AgentUsage, TokenUsage, UsageLimit } from "../api";
import { compactTokens as compact, formatCost, isEmpty, usageDetail, usageLabel } from "../usage";

const limitNames = new Map(Object.entries({
  five_hour: "Session",
  seven_day: "Week",
  seven_day_opus: "Opus week",
  seven_day_sonnet: "Sonnet week",
}));

/** What each meter says, for the popover that explains them (a phone has no tooltips). */
const meaning = new Map(Object.entries({
  Context: "How full the agent's context is: the conversation, the files it read and its tools. Near full, the agent compacts it (sums up what came before) and may lose details; a new session starts empty.",
  Session: "How much of your plan's five-hour limit is used, across all your sessions. At the limit the agent stops; it can go on by itself when the limit resets (Settings → Agents → Usage limits).",
  Week: "How much of your plan's weekly limit is used, across all your sessions.",
  "Opus week": "How much of your plan's weekly limit for Opus models is used.",
  "Sonnet week": "How much of your plan's weekly limit for Sonnet models is used.",
  Cost: "What this session's tokens would cost at the API's prices (Settings → Agents → Prices). On a subscription you pay the plan, not this: it says what the work took.",
  Used: "The tokens this session used. Its model has no price, so there is no cost (Settings → Agents → Prices).",
}));

/**
 * How full the agent's context is and how much of the plan's limits are used,
 * as small bars, and what the session spent so far. In a narrow session (a
 * phone, the task's side panel) the bars go and the numbers stay, on one line.
 */
export function UsageMeters({ usage, spent }: { usage: AgentUsage | null | undefined; spent?: TokenUsage | null }) {
  const id = useId();
  const meters: { label: string; percent: number; detail: string }[] = [];
  const { context_tokens: tokens, context_window: window } = usage ?? { context_tokens: null, context_window: null };

  if (tokens != null && window) {
    meters.push({
      label: "Context",
      percent: (tokens / window) * 100,
      detail: `${compact(tokens)} of ${compact(window)} tokens in the context`,
    });
  }

  for (const limit of usage?.limits ?? []) {
    const name = limitNames.get(limit.kind);

    if (name) meters.push({ label: name, percent: limit.used_percent, detail: limitDetail(name, limit) });
  }

  const showSpent = spent && !isEmpty(spent);

  if (meters.length === 0 && !showSpent) return null;
  const spentLabel = spent && formatCost(spent) ? "Cost" : "Used";
  const explained = [...meters.map((m) => ({ label: m.label, detail: m.detail })), ...(showSpent ? [{ label: spentLabel, detail: usageDetail(spent) }] : [])];

  return (
    <div className="ml-auto flex min-w-0 items-center gap-1">
    <ul aria-label="Usage" className="flex min-w-0 flex-wrap items-center justify-end gap-x-3 gap-y-1 max-sm:gap-x-2.5 @max-xl/session:gap-x-2.5">
      {meters.map((m) => (
        <li key={m.label} title={m.detail} className="flex items-center gap-1.5 text-[12px] text-muted">
          <span>{m.label}</span>
          <span aria-hidden="true" className="h-1.5 w-8 overflow-hidden rounded-full bg-surface-2 max-sm:hidden @max-xl/session:hidden">
            <span className={clsx("block h-full rounded-full", barColor(m.percent))} style={{ width: `${Math.min(100, m.percent)}%` }} />
          </span>
          <span className="tabular-nums">
            {Math.round(m.percent)}%<span className="sr-only">: {m.detail}</span>
          </span>
        </li>
      ))}
      {showSpent && (
        <li title={usageDetail(spent)} className="flex items-center gap-1.5 text-[12px] text-muted">
          <span>{spentLabel}</span>
          <span className="tabular-nums">
            {usageLabel(spent)}
            <span className="sr-only">: {usageDetail(spent)}</span>
          </span>
        </li>
      )}
    </ul>
        <button type="button" popoverTarget={id} aria-label="What these numbers say" title="What these numbers say" className="flex size-7 items-center justify-center rounded-md text-subtle hover:bg-surface-2 hover:text-fg">
          <Info size={13} aria-hidden="true" />
        </button>
        <div id={id} popover="auto" role="dialog" aria-label="What these numbers say" className="m-auto w-[min(26rem,calc(100vw-2rem))] rounded-xl border border-line-strong bg-panel p-4 text-fg shadow-xl backdrop:bg-black/40">
          <dl className="flex flex-col gap-3 text-[13px]">
            {explained.map((m) => (
              <div key={m.label}>
                <dt className="font-semibold">{m.label}</dt>
                <dd className="mt-0.5 text-fg-2">{meaning.get(m.label) ?? ""}</dd>
                <dd className="mt-0.5 font-mono text-[12px] text-subtle">{m.detail}</dd>
              </div>
            ))}
          </dl>
        </div>
    </div>
  );
}

function barColor(percent: number): string {
  if (percent >= 95) return "bg-danger";

  if (percent >= 80) return "bg-waiting";

  return "bg-muted";
}


function limitDetail(name: string, limit: UsageLimit): string {
  const used = `${name} limit: ${Math.round(limit.used_percent)}% used`;

  if (limit.resets_at === null) return used;
  const at = new Date(limit.resets_at * 1000);
  const sameDay = at.toDateString() === new Date().toDateString();
  const when = at.toLocaleString(undefined, sameDay ? { hour: "2-digit", minute: "2-digit" } : { weekday: "short", hour: "2-digit", minute: "2-digit" });

  return `${used}, resets ${when}`;
}
