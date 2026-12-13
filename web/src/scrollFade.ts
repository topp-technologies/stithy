import { useCallback, useEffect, useRef, useState } from "react";

const FADES = {
  none: "",
  right: "[mask-image:linear-gradient(to_right,black_85%,transparent)]",
  left: "[mask-image:linear-gradient(to_left,black_85%,transparent)]",
  both: "[mask-image:linear-gradient(to_right,transparent,black_12%,black_88%,transparent)]",
} as const;

/**
 * A row that scrolls sideways on narrow screens: its edges fade while more is
 * off-screen there, so it reads as scrollable, and the element marked
 * `aria-current` or `aria-selected` is scrolled into view (on `key` changes).
 */
export function useScrollFade<T extends HTMLElement>(key?: string | null) {
  const ref = useRef<T>(null);
  const [fade, setFade] = useState<keyof typeof FADES>("none");

  const measure = useCallback(() => {
    const el = ref.current;

    if (!el) return;
    const left = el.scrollLeft > 4;
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 4;

    setFade(left && right ? "both" : left ? "left" : right ? "right" : "none");
  }, []);

  useEffect(() => {
    const el = ref.current;
    const current = el?.querySelector<HTMLElement>("[aria-current]:not([aria-current=false]), [aria-selected=true]");

    // Only as far as it takes to show it whole (a row that starts at its first item reads best),
    // and only the row: the page stays where it is.
    if (el && current) {
      const start = current.offsetLeft - el.offsetLeft;
      const end = start + current.offsetWidth;

      if (end > el.scrollLeft + el.clientWidth) el.scrollLeft = end - el.clientWidth + 24;
      else if (start < el.scrollLeft) el.scrollLeft = Math.max(0, start - 24);
    }

    measure();
    window.addEventListener("resize", measure);

    return () => window.removeEventListener("resize", measure);
  }, [key, measure]);

  return { ref, onScroll: measure, fade: FADES[fade] };
}
