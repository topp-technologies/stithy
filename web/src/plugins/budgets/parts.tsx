// What Budgets' views share (a project's and a task's, and budgets per person):
// amounts as Stithy writes them, and how much of a limit is used.

import clsx from "clsx";

/** "$4.10", and below a cent "<$0.01", as Stithy writes costs. */
export function dollars(usd: number): string {
  return usd > 0 && usd < 0.01 ? "<$0.01" : `$${usd.toFixed(2)}`;
}

/** "Dec 1" from "2026-12-01". */
export function day(isoDate: string): string {
  return new Date(`${isoDate}T00:00:00Z`).toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
}

export const amount = (typed: string): number | null => {
  const v = Number.parseFloat(typed.replace(/[$,\s]/g, ""));

  return Number.isFinite(v) && v > 0 ? v : null;
};

export const asText = (v: number | null) => (v === null ? "" : String(v));

/** How much of a limit is used, as a thin bar. */
export function BudgetBar({ spent, limit, label }: { spent: number; limit: number; label: string }) {
  const share = Math.min(1, spent / limit);

  return (
    <div
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={limit}
      aria-valuenow={Math.min(spent, limit)}
      aria-valuetext={`${dollars(spent)} of ${dollars(limit)}`}
      className="h-1.5 overflow-hidden rounded-full bg-line"
    >
      <div className={clsx("h-full rounded-full", share >= 1 ? "bg-waiting" : share >= 0.8 ? "bg-accent" : "bg-done")} style={{ width: `${share * 100}%` }} />
    </div>
  );
}
