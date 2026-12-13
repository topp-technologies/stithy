/** Backlog grey, done green, the steps between warm to cool. */
export function stateColor(i: number, n: number) {
  if (i === 0) return "var(--color-line-strong)";

  if (i === n - 1) return "var(--color-working)";

  return ["var(--color-waiting)", "var(--color-accent)", "#7aa7c7", "#c49bff"][(i - 1) % 4]!;
}
