import { useLayoutEffect, useRef } from "react";

import { frameIfAny } from "./plugins/frame";

/** Where each kept element was scrolled to, by key, while its page is away (for this tab's life). */
const kept = new Map<string, { left: number; top: number }>();

/** In a plugin's view (a board view): its frame is made anew each time, so the bridge keeps it. */
function stored(key: string): { left: number; top: number } | undefined {
  const at = frameIfAny()?.kept(`scroll:${key}`)?.split(",").map(Number);

  return at && at.length === 2 && at.every(Number.isFinite) ? { left: at[0]!, top: at[1]! } : undefined;
}

/**
 * Keeps an element's scroll position under `key` and puts it back when the
 * element is shown again, e.g. a board column after a task was opened and
 * closed. `ready`: its content is there (restoring an empty list would stay at the top).
 */
export function useKeptScroll<T extends HTMLElement>(key: string, ready = true) {
  const ref = useRef<T>(null);

  useLayoutEffect(() => {
    const el = ref.current;

    if (!el || !ready) return;
    const at = kept.get(key) ?? stored(key);

    if (at) {
      el.scrollLeft = at.left;
      el.scrollTop = at.top;
    }

    let later: ReturnType<typeof setTimeout> | undefined;
    const bridge = frameIfAny();
    const save = () => void bridge?.keep(`scroll:${key}`, `${el.scrollLeft},${el.scrollTop}`).catch(() => {});

    const keep = () => {
      kept.set(key, { left: el.scrollLeft, top: el.scrollTop });

      if (!bridge) return;
      clearTimeout(later);
      later = setTimeout(() => {
        later = undefined;
        save();
      }, 250);
    };

    // A frame can go at any moment (a task opened): what waits is saved at once then.
    const now = () => {
      if (later === undefined) return;
      clearTimeout(later);
      later = undefined;
      save();
    };

    el.addEventListener("scroll", keep, { passive: true });
    addEventListener("pagehide", now);
    el.addEventListener("pointerdown", now, { capture: true });

    return () => {
      el.removeEventListener("scroll", keep);
      removeEventListener("pagehide", now);
      el.removeEventListener("pointerdown", now, { capture: true });
      now();
    };
  }, [key, ready]);

  return ref;
}
