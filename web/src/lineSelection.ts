import { useEffect, useRef, useState, type MouseEvent, type PointerEvent } from "react";

import type { DiffSide } from "./api";

/** Lines `from..=to` on one side of a diff (a plain file only has "new"). */
export interface LineRange {
  side: DiffSide;
  from: number;
  to: number;
}

export const rangeLabel = (r: Pick<LineRange, "from" | "to">) => (r.from === r.to ? `line ${r.from}` : `lines ${r.from}–${r.to}`);

export const inRange = (r: LineRange | null, side: DiffSide, line: number | undefined) =>
  !!r && line !== undefined && r.side === side && line >= r.from && line <= r.to;

/**
 * Selecting lines by their numbers: click one, shift-click or drag to extend.
 * On touch screens a second tap extends a single selected line to a range,
 * and tapping the only selected line again clears it.
 */
export function useLineSelection() {
  const [range, setRange] = useState<LineRange | null>(null);
  const anchor = useRef<number | null>(null);
  const dragging = useRef(false);

  useEffect(() => {
    const stop = () => {
      dragging.current = false;
    };

    window.addEventListener("pointerup", stop);

    return () => window.removeEventListener("pointerup", stop);
  }, []);

  const select = (side: DiffSide, line: number, extend: boolean) => {
    setRange((r) => {
      if (extend && r && r.side === side && anchor.current !== null) {
        return { side, from: Math.min(anchor.current, line), to: Math.max(anchor.current, line) };
      }

      anchor.current = line;

      return { side, from: line, to: line };
    });
  };

  /** Props for a line number's button. */
  const handlers = (side: DiffSide, line: number) => ({
    onPointerDown: (e: PointerEvent) => {
      if (e.pointerType !== "mouse" || e.button !== 0) return;
      e.preventDefault(); // no text selection while dragging
      dragging.current = true;
      select(side, line, e.shiftKey);
    },
    onPointerEnter: (e: PointerEvent) => {
      if (dragging.current && e.pointerType === "mouse") select(side, line, true);
    },
    onClick: (e: MouseEvent) => {
      // Mice are handled on pointerdown; this is touch and the keyboard.
      if (e.nativeEvent instanceof globalThis.PointerEvent && e.nativeEvent.pointerType === "mouse") return;

      if (e.shiftKey) return select(side, line, true);

      if (range && range.side === side && range.from === range.to) {
        if (range.from === line) return setRange(null);

        return select(side, line, true);
      }

      select(side, line, false);
    },
    "aria-pressed": inRange(range, side, line),
  });

  return { range, setRange, clear: () => setRange(null), handlers };
}
