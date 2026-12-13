import clsx from "clsx";

import type { Place } from "../turn";

/**
 * How far a task is in its workflow: a segment per column, the done ones dim, its own in the colour
 * of where it stands (waiting, stuck, working…). Hovering a segment names the column. `wide` fills
 * the width, for the cards of "Whose turn"; else small, for the table and the rows.
 */
export function Progress({ steps, index, place, wide }: { steps: string[]; index: number; place: Place; wide?: boolean }) {
  const color = { yours: "bg-waiting", stuck: "bg-danger", working: "bg-working", theirs: "bg-muted", next: "bg-[#6b6257]", done: "bg-done" }[place];

  return (
    <span className={clsx("gap-0.5 align-middle", wide ? "flex w-full" : "inline-flex")} role="img" aria-label={`Column ${index + 1} of ${steps.length}: ${steps[index] ?? ""}`}>
      {steps.map((step, i) => (
        <span key={i} data-step={step} className={clsx("group/step relative py-1.5", wide && "flex-1")}>
          <span className={clsx("block rounded-sm", wide ? "h-1 w-full" : "h-1.5 w-3", i < index ? "bg-[#6b6257]" : i === index ? color : "bg-line")} />
          <span className="pointer-events-none absolute top-full mt-1 left-1/2 z-20 hidden -translate-x-1/2 rounded-md border border-line-strong bg-surface-2 px-2 py-1 text-[11.5px] whitespace-nowrap text-fg shadow-lg group-hover/step:block">
            {step}
          </span>
        </span>
      ))}
    </span>
  );
}
