import clsx from "clsx";

import { shownState, waitingOnLabel } from "../agents";
import type { SessionState } from "../api";

export const stateLabel: Record<SessionState, string> = {
  starting: "starting",
  working: "working",
  waiting: "needs you",
  idle: "idle",
  exited: "exited",
};

const dotColor: Record<SessionState, string> = {
  starting: "bg-line-strong",
  working: "bg-working",
  waiting: "bg-waiting",
  idle: "bg-subtle",
  exited: "bg-[#3a332a]",
};

export function StateDot({ state, className }: { state: SessionState; className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={clsx("inline-block size-2 shrink-0 rounded-full", dotColor[state], state === "working" && "animate-pulse", className)}
    />
  );
}

const pillColor: Record<SessionState, string> = {
  starting: "bg-surface-2 text-muted",
  working: "bg-working-soft text-working",
  waiting: "bg-waiting-soft text-waiting",
  idle: "bg-surface-2 text-muted",
  exited: "bg-surface-2 text-subtle",
};

/** `busy`: sub-agents still working; an idle agent then shows as waiting on them. */
/** `compact`: only the dot on phones, the label stays for screen readers. */
export function StatePill({ state, busy = 0, compact }: { state: SessionState; busy?: number; compact?: boolean }) {
  const shown = shownState(state, busy);
  const label = shown !== state ? waitingOnLabel(busy) : stateLabel[state];

  return (
    <span
      title={label}
      className={clsx(
        "inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[12px] whitespace-nowrap",
        pillColor[shown],
        compact && "max-sm:bg-transparent max-sm:px-0",
      )}
    >
      <StateDot state={shown} />
      <span className={clsx(compact && "max-sm:sr-only")}>{label}</span>
    </span>
  );
}
