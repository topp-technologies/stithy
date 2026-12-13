import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from "react";
import clsx from "clsx";
import type { LucideIcon } from "lucide-react";

// The menu that adds a trigger or a step, the same in the workflow and the
// automation editor: opened by a canvas's "+", its toolbar, or "Goes on to".

/** Where the menu opens: under the button that opened it, or above it when there's more room there. */
export interface MenuSpot {
  x: number;
  y: number;
  above: number;
}

export interface AddItem {
  /** What is picked: a kind, or e.g. "to:<id>" for an existing step. */
  value: string;
  label: string;
  icon: LucideIcon;
  /** The icon's background and colour, by group. */
  tone: string;
  round?: boolean;
  /** Why it can't be picked here: shown under it, greyed. */
  disabled?: string;
  /** The plugin it comes from: "from Slack ping". */
  from?: string;
}

/** A heading ("When", "Then", "If it fails") and what can be picked under it. */
export interface AddGroup {
  title: string;
  items: AddItem[];
}

/** The spot under (or above) the element clicked. */
export function spotOf(e: ReactMouseEvent): MenuSpot {
  const r = e.currentTarget.getBoundingClientRect();

  return { x: r.left, y: r.bottom + 4, above: r.top - 4 };
}

/** At the menu's foot: where more steps come from (the marketplace's Workflows & automations). */
export interface AddMore {
  label: string;
  detail: string;
  onPick: () => void;
}

export function AddMenu({ at, groups, onPick, onClose, label = "Add", more }: { at: MenuSpot; groups: AddGroup[]; onPick: (value: string) => void; onClose: () => void; label?: string; more?: AddMore }) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const down = (e: PointerEvent) => {
      if (!(e.target instanceof globalThis.Node && ref.current?.contains(e.target))) onClose();
    };

    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    // The focus goes into the menu, and back to what opened it when it closes.
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key);

    return () => {
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key);

      if (opener?.isConnected && ref.current?.contains(document.activeElement)) opener.focus({ preventScroll: true });
    };
    // Once per opening: a new onClose each render mustn't take the focus back.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Arrows, Home and End move between the items; Tab leaves and closes it, as a menu does.
  const move = (e: ReactKeyboardEvent) => {
    const items = [...(ref.current?.querySelectorAll<HTMLElement>("[role=menuitem]:not(:disabled)") ?? [])];
    const at = items.findIndex((x) => x === document.activeElement);
    const to = e.key === "ArrowDown" ? at + 1 : e.key === "ArrowUp" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : null;

    if (e.key === "Tab") {
      e.preventDefault();
      onClose();

      return;
    }

    if (to === null || !items.length) return;
    e.preventDefault();
    items[(to + items.length) % items.length]?.focus();
  };

  // Kept on screen, measured once it's rendered.
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => setHeight(ref.current?.scrollHeight ?? 0), []);
  const shown = height > 0;

  // Into the first item once it shows (hidden, it can't take the focus).
  useEffect(() => {
    if (shown) ref.current?.querySelector<HTMLElement>("[role=menuitem]:not(:disabled)")?.focus({ preventScroll: true });
  }, [shown]);
  const left = Math.max(8, Math.min(at.x, window.innerWidth - 264));
  // Under the button if it fits; else on the side with more room, scrolling.
  const below = window.innerHeight - at.y - 8;
  // Not over the app's top bar: upward room ends at its bottom edge.
  const ceiling = (document.querySelector("header")?.getBoundingClientRect().bottom ?? 0) + 8;
  const up = at.above - ceiling;
  // Under it also when a fair part of the list fits there: scrolling a menu beats covering the page.
  const under = height <= below || below >= up || below >= 240;
  // A long list stays a menu, not a page: it scrolls past about 26 rows.
  const room = Math.min(under ? below : up, 560);
  const top = under ? at.y : at.above - Math.min(height, room);
  // On a phone, a sheet along the bottom, over the step's sheet: a popover there covered half its head.
  const phone = window.innerWidth < 640;

  return (
    <div
      ref={ref}
      role="menu"
      aria-label={label}
      onKeyDown={move}
      style={phone ? { visibility: height ? "visible" : "hidden" } : { left, top, maxHeight: Math.max(room, 160), visibility: height ? "visible" : "hidden" }}
      className="fixed z-50 flex max-h-[calc(100dvh-16px)] w-64 flex-col max-sm:inset-x-2 max-sm:bottom-[max(0.5rem,env(safe-area-inset-bottom))] max-sm:max-h-[70dvh] max-sm:w-auto gap-1 overflow-auto rounded-xl border border-line-strong bg-panel p-1.5 shadow-2xl"
    >
      {groups
        .filter((g) => g.items.length)
        .map(({ title, items }) => (
          <div key={title} role="group" aria-label={title} className="flex flex-col">
            <p className="px-2 pt-1.5 pb-1 text-[10.5px] tracking-wide text-subtle uppercase">{title}</p>
            {items.map(({ value, label: text, icon: Icon, tone, round, disabled, from }) => (
              <button
                key={value}
                role="menuitem"
                type="button"
                tabIndex={-1}
                disabled={!!disabled}
                onClick={() => onPick(value)}
                className="flex items-center gap-2.5 rounded-lg px-2 py-1.5 text-left outline-none hover:bg-surface-2 focus-visible:bg-surface-2 focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-50 disabled:hover:bg-transparent max-sm:py-2.5"
              >
                <span className={clsx("flex size-7 shrink-0 items-center justify-center", round ? "rounded-full" : "rounded-md", tone)}>
                  <Icon size={14} aria-hidden="true" />
                </span>
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-[12.5px] text-fg-2">{text}</span>
                  {from && <span className="truncate text-[11px] text-subtle">from {from}</span>}
                  {disabled && <span className="text-[11px] text-subtle">{disabled}</span>}
                </span>
              </button>
            ))}
          </div>
        ))}
      {more && (
        <button
          role="menuitem"
          type="button"
          tabIndex={-1}
          onClick={() => {
            onClose();
            more.onPick();
          }}
          className="mt-0.5 flex flex-col rounded-lg border-t border-line px-2 py-2 text-left outline-none hover:bg-surface-2 focus-visible:bg-surface-2 focus-visible:ring-1 focus-visible:ring-accent max-sm:py-2.5"
        >
          <span className="text-[12.5px] font-medium text-accent">{more.label}</span>
          <span className="text-[11px] text-subtle">{more.detail}</span>
        </button>
      )}
    </div>
  );
}
