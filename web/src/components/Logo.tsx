import { useId } from "react";

/** The anvil mark: ember, its face still glowing from the last strike. */
export function Logo({ className }: { className?: string }) {
  const glow = useId();

  return (
    <svg viewBox="0 0 64 64" aria-hidden="true" className={className}>
      <defs>
        <linearGradient id={glow} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0.08" stopColor="var(--color-glow)" />
          <stop offset="0.42" stopColor="var(--color-accent)" />
        </linearGradient>
      </defs>
      <path
        d="M3 20C10 18 15 15 20 15H61V25H53C48 25 45 28 45 32V37H51L56 49H16L21 37H28V32C28 28 25 26 21 26C13 26 8 24 3 20Z"
        fill={`url(#${glow})`}
      />
    </svg>
  );
}
