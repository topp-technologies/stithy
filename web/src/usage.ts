import type { TokenUsage } from "./api";

/** A token count in short: 950, 12k, 1.2M. */
export function compactTokens(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(1)}M`;

  if (n >= 1000) return `${Math.round(n / 1000)}k`;

  return String(n);
}

export function tokens(u: TokenUsage): number {
  return u.input + u.output + u.cache_read + u.cache_write;
}

/**
 * What the tokens cost at API prices: "$0.42", "<$0.01", "≥ $1.20" when some
 * tokens have no known price, or null when none do.
 */
export function formatCost(u: TokenUsage): string | null {
  if (u.cost_usd <= 0) return null;
  const amount = u.cost_usd < 0.01 ? "<$0.01" : `$${u.cost_usd.toFixed(2)}`;

  return u.unpriced_tokens > 0 ? `≥ ${amount}` : amount;
}

/** The cost, or else the token count: what a row shows. */
export function usageLabel(u: TokenUsage): string {
  return formatCost(u) ?? `${compactTokens(tokens(u))} tokens`;
}

/** The tokens in detail, for a tooltip or a screen reader. */
export function usageDetail(u: TokenUsage): string {
  const parts = [
    `in ${compactTokens(u.input)}`,
    `out ${compactTokens(u.output)}`,
    `cache read ${compactTokens(u.cache_read)}`,
    `cache write ${compactTokens(u.cache_write)}`,
  ].join(" · ");

  const cost = formatCost(u);
  const unpriced = u.unpriced_tokens > 0 ? `; ${compactTokens(u.unpriced_tokens)} tokens of models without a known price` : "";

  return cost ? `${cost} at API prices: ${parts}${unpriced}` : `Tokens ${parts}${unpriced}`;
}

export function isEmpty(u: TokenUsage | null | undefined): boolean {
  return !u || (tokens(u) === 0 && u.cost_usd === 0);
}
