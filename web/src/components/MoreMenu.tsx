import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import clsx from "clsx";
import { Ellipsis } from "lucide-react";

export type MenuItem = {
  label: string;
  icon?: ReactNode;
  onSelect: () => void;
  disabled?: boolean;
  /** Shown as a tooltip, e.g. why the item is disabled. */
  title?: string;
  danger?: boolean;
  className?: string;
};

/** A "⋯" button with a dropdown for a page's less frequent actions. */
export function MoreMenu({ label, items }: { label: string; items: MenuItem[] }) {
  const [open, setOpen] = useState(false);
  // Opens leftwards when there's no room on the right.
  const [flip, setFlip] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  // Enabled items that are shown at this screen size.
  const focusable = () =>
    [...(root.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]:not(:disabled)") ?? [])].filter((b) => b.offsetParent);

  useEffect(() => {
    if (!open) return;
    focusable()[0]?.focus();
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    document.addEventListener("pointerdown", away);

    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  const close = () => {
    setOpen(false);
    button.current?.focus();
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") return close();

    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const list = focusable();
    const i = list.findIndex((el) => el === document.activeElement);
    list[(i + (e.key === "ArrowDown" ? 1 : list.length - 1)) % list.length]?.focus();
  };

  return (
    <div ref={root} className="relative" onKeyDown={onKey}>
      <button
        ref={button}
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => {
          setFlip((button.current?.getBoundingClientRect().left ?? 0) + 208 > window.innerWidth);
          setOpen((v) => !v);
        }}
        className="flex size-9 items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg max-sm:size-11"
      >
        <Ellipsis size={18} aria-hidden="true" />
      </button>
      {open && (
        <div
          role="menu"
          aria-label={label}
          className={clsx(
            "absolute top-full z-30 mt-1 flex min-w-48 flex-col rounded-lg border border-line-strong bg-panel p-1 shadow-xl",
            flip ? "right-0" : "left-0",
          )}
        >
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              disabled={item.disabled}
              title={item.title}
              onClick={() => {
                close();
                item.onSelect();
              }}
              className={clsx(
                "flex min-h-9 items-center gap-2.5 rounded-md px-2.5 text-left text-[13px] outline-none hover:bg-surface-2 focus-visible:bg-surface-2 disabled:opacity-50 max-sm:min-h-11",
                item.danger ? "text-[#f2a7a7]" : "text-fg-2",
                item.className,
              )}
            >
              {item.icon}
              {item.disabled && item.title ? (
                <span className="flex flex-col">
                  {item.label}
                  <span className="text-[11.5px] text-subtle">{item.title}</span>
                </span>
              ) : (
                item.label
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
