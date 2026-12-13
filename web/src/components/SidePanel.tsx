import { createContext, useContext, useEffect, useState, useSyncExternalStore, type PointerEvent, type ReactNode } from "react";
import { useRouterState } from "@tanstack/react-router";
import { X } from "lucide-react";

const WIDE = "(min-width: 1280px)";

/** True on wide screens, where task and session pages open in a panel next to the list. */
export function useWideScreen() {
  return useSyncExternalStore(
    (cb) => {
      const mq = window.matchMedia(WIDE);
      mq.addEventListener("change", cb);

      return () => mq.removeEventListener("change", cb);
    },
    () => window.matchMedia(WIDE).matches,
  );
}

/** The history entry the panel was opened on; null outside a panel. */
const PanelContext = createContext<number | null>(null);
export const PanelOrigin = PanelContext.Provider;

/** The position of the current page in the browser history. */
export function useHistoryIndex() {
  return useRouterState({ select: (s) => s.location.state.__TSR_index ?? 0 });
}

/** False for the first page shown in a panel: there it closes instead of going back. */
export function useCanGoBackInPanel() {
  const origin = useContext(PanelContext);
  const index = useHistoryIndex();

  return origin === null || index > origin;
}

/**
 * How wide a panel starts and may get. A page (a task) opened beside another wants room; a
 * conversation (the assistant) less, and stays beside every page, where the page wants it.
 */
const SIZES = {
  page: { store: "stithy.panel.width", min: 480, initial: () => Math.min(960, window.innerWidth * 0.55) },
  chat: { store: "stithy.panel.chat.width", min: 380, initial: () => Math.min(560, window.innerWidth * 0.34) },
} as const;

type PanelSize = keyof typeof SIZES;

/** What the page next to the panel keeps at least. */
const KEEP = 420;

function clamp(w: number, size: PanelSize) {
  const { min } = SIZES[size];

  return Math.round(Math.min(Math.max(w, min), Math.max(min, window.innerWidth - KEEP)));
}

function initialWidth(size: PanelSize) {
  try {
    const saved = Number(localStorage.getItem(SIZES[size].store));

    if (saved > 0) return clamp(saved, size);
  } catch {
    // No storage: use the default.
  }

  return clamp(SIZES[size].initial(), size);
}

/** A panel on the right of the page, resized from its left edge; the width is remembered. */
export function SidePanel({ label, onClose, size = "page", children }: { label: string; onClose: () => void; size?: PanelSize; children: ReactNode }) {
  const [width, setWidth] = useState(() => initialWidth(size));
  const [dragging, setDragging] = useState(false);

  useEffect(() => {
    try {
      localStorage.setItem(SIZES[size].store, String(width));
    } catch {
      // Not remembered then.
    }
  }, [width, size]);

  useEffect(() => {
    const onResize = () => setWidth((w) => clamp(w, size));
    window.addEventListener("resize", onResize);

    return () => window.removeEventListener("resize", onResize);
  }, [size]);

  const onPointerDown = (e: PointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    e.preventDefault();
  };

  const onPointerMove = (e: PointerEvent) => dragging && setWidth(clamp(window.innerWidth - e.clientX, size));

  return (
    <section
      aria-label={label}
      style={{ width }}
      className="relative flex shrink-0 flex-col border-l border-line bg-bg [&>div>div>header]:pr-14"
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the panel"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={() => setDragging(false)}
        onDoubleClick={() => setWidth(clamp(SIZES[size].initial(), size))}
        className="absolute inset-y-0 -left-1 z-20 w-2 cursor-col-resize hover:bg-accent/40 data-[dragging=true]:bg-accent/60"
        data-dragging={dragging}
      />
      <button
        type="button"
        aria-label="Close"
        title="Close"
        onClick={onClose}
        className="absolute top-2.5 right-2.5 z-10 flex size-8 items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg"
      >
        <X size={16} aria-hidden="true" />
      </button>
      <div className={dragging ? "pointer-events-none min-h-0 flex-1 overflow-auto select-none" : "min-h-0 flex-1 overflow-auto"}>
        {children}
      </div>
    </section>
  );
}
