import clsx from "clsx";
import { Check, ChevronDown } from "lucide-react";

import type { WorkflowState } from "../api";
import { stateColor } from "../stateColor";
import { Dot, Dropdown } from "./Dropdown";

/**
 * The task's column as a pill in the board column's color, with the step it
 * is at when the column has steps ("Review · Your review"; a phone shows the
 * step alone). It opens the column's steps and, with `onMove`, the list of
 * columns to move the task to.
 */
export function TaskState({
  states,
  state,
  stage,
  onMove,
  disabled,
}: {
  states: WorkflowState[];
  state: string;
  stage: string | null;
  onMove?: (state: string) => void;
  disabled?: boolean;
}) {
  const options = states.map((s, i) => ({ value: s.id, label: s.name, color: stateColor(i, states.length) }));
  const current = options.find((o) => o.value === state) ?? { value: state, label: state, color: "var(--color-line-strong)" };
  const here = states.find((s) => s.id === state);
  const step = here?.stages?.find((s) => s.id === stage);

  const style = {
    backgroundColor: `color-mix(in oklab, ${current.color} 14%, transparent)`,
    borderColor: `color-mix(in oklab, ${current.color} 45%, transparent)`,
  };

  // On a phone the title keeps most of the room.
  const pill = "inline-flex min-w-0 max-sm:max-w-full shrink items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px] font-medium text-fg-2";

  const label = (
    <>
      <Dot color={current.color} />
      {/* The column and its step ("Pull request · Open"); on a phone it has a line of its own under the title. */}
      <span className="truncate">{current.label}</span>
      {step && (
        <span className="truncate font-normal text-muted">
          <span> · </span>
          {step.name}
        </span>
      )}
    </>
  );

  const steps = (here?.stages?.length ?? 0) > 0 ? <StageSteps state={here} stage={stage} /> : undefined;

  if (!onMove && !steps)
    return (
      <span className={pill} style={style}>
        {label}
      </span>
    );

  return (
    <Dropdown
      aria-label="State"
      heading={onMove ? "Move to" : undefined}
      above={steps}
      value={state}
      options={onMove ? options : []}
      onChange={(s) => onMove?.(s)}
      disabled={disabled}
      style={style}
      className={`${pill} transition-colors outline-none hover:text-fg focus-visible:ring-2 focus-visible:ring-accent max-sm:py-1.5 max-sm:px-2`}
    >
      {label}
      <ChevronDown size={13} aria-hidden="true" className="shrink-0 text-subtle" />
    </Dropdown>
  );
}

/**
 * Where the task is inside its column, for a state with steps: each step in
 * order, the ones before done, the current one marked.
 */
function StageSteps({ state, stage }: { state: WorkflowState | undefined; stage: string | null }) {
  const stages = state?.stages ?? [];
  const at = stages.findIndex((s) => s.id === stage);

  return (
    <div className="flex flex-col gap-1 border-b border-line px-2 pt-1 pb-2 mb-1">
      <p className="pb-0.5 text-[12px] text-subtle max-sm:text-center max-sm:text-[13px]">In {state!.name}</p>
      <ol aria-label={`Stages of ${state!.name}`} className="flex flex-col gap-0.5 text-[13px] max-sm:text-[15px]">
        {stages.map((s, i) => {
          const done = at >= 0 && i < at;
          const current = i === at;

          return (
            <li
              key={s.id}
              aria-current={current ? "step" : undefined}
              className={clsx("flex items-center gap-2 rounded-lg px-1.5 py-1", current ? "bg-accent-soft font-medium text-fg" : done ? "text-muted" : "text-subtle")}
            >
              {done ? (
                <Check size={13} aria-hidden="true" className="shrink-0 text-done" />
              ) : (
                <span className={clsx("mx-[3px] size-1.5 shrink-0 rounded-full", current ? "bg-accent" : "border border-line-strong")} aria-hidden="true" />
              )}
              {s.name}
            </li>
          );
        })}
      </ol>
    </div>
  );
}
