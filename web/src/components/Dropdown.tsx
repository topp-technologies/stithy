import { useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import clsx from "clsx";
import { Check, ChevronDown } from "lucide-react";

export interface DropdownOption {
  value: string;
  label: string;
  /** A second, quieter line. */
  description?: string;
  /** A dot in this color before the label (board columns). */
  color?: string;
  disabled?: boolean;
}

/**
 * A select in the app's look: a button that opens the list of options, below
 * it on wide screens and as a sheet from the bottom on phones. The current
 * option is marked. The list is a popover, so it shows above dialogs and
 * closes on a click elsewhere or Escape.
 */
export function Dropdown({
  id,
  value,
  options,
  onChange,
  disabled,
  title,
  heading,
  above,
  className,
  style,
  children,
  "aria-label": ariaLabel,
}: {
  id?: string;
  value: string;
  options: DropdownOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
  title?: string;
  /** A line above the options, e.g. "Move to". */
  heading?: string;
  /** Something to read above the heading and options, e.g. the steps of a column. */
  above?: ReactNode;
  /** Classes of the button; the default looks like a form field. */
  className?: string;
  style?: CSSProperties;
  /** What the button shows; the default is the current option and a chevron. */
  children?: ReactNode;
  "aria-label"?: string;
}) {
  const listId = useId();
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<CSSProperties>({});
  const current = options.find((o) => o.value === value) ?? options[0];

  // Below the button, or above it when there is more room there; phones get a sheet.
  const position = () => {
    const at = button.current?.getBoundingClientRect();

    if (!at) return;

    if (window.innerWidth < 640) {
      setPlace({ inset: "auto 0 0 0", maxHeight: "70vh" });

      return;
    }

    // In a plugin's frame that is as tall as what it shows, the frame grows to fit the list below.
    const fits = document.documentElement.dataset.stithyFit === "1";
    const below = fits ? 420 : window.innerHeight - at.bottom - 12;
    const above = at.top - 12;
    const up = below < 240 && above > below;
    setPlace({
      left: Math.min(at.left, window.innerWidth - 240),
      minWidth: Math.max(at.width, 200),
      maxWidth: Math.max(window.innerWidth - at.left - 12, 240),
      maxHeight: Math.min(up ? above : below, 420),
      // A popover comes with "inset: 0": the sides not set here are cleared, or "top: 0" pinned a list meant
      // to open upwards to the top of the window.
      right: "auto",
      ...(up ? { top: "auto", bottom: window.innerHeight - at.top + 6 } : { top: at.bottom + 6, bottom: "auto" }),
    });
  };

  useEffect(() => {
    const popup = list.current;

    if (!popup) return;
    const place = (e: ToggleEvent) => e.newState === "open" && position();
    const toggle = (e: ToggleEvent) => setOpen(e.newState === "open");
    popup.addEventListener("beforetoggle", place);
    popup.addEventListener("toggle", toggle);

    return () => {
      popup.removeEventListener("beforetoggle", place);
      popup.removeEventListener("toggle", toggle);
    };
  });

  useEffect(() => {
    if (!open) return;
    (list.current?.querySelector<HTMLElement>("[aria-selected=true]") ?? options_(list.current)[0])?.focus();
    const follow = (e: Event) => !(e.target instanceof Node && list.current?.contains(e.target)) && position();
    window.addEventListener("resize", follow);
    window.addEventListener("scroll", follow, true);

    return () => {
      window.removeEventListener("resize", follow);
      window.removeEventListener("scroll", follow, true);
    };
  }, [open]);

  const close = () => {
    list.current?.hidePopover();
    button.current?.focus();
  };

  const choose = (option: DropdownOption) => {
    close();

    if (option.value !== value) onChange(option.value);
  };

  const openWith = (e: KeyboardEvent) => {
    if (open || !["ArrowDown", "ArrowUp"].includes(e.key)) return;
    e.preventDefault();
    list.current?.showPopover();
  };

  // Arrows, Home and End move between options; a letter jumps to the next one starting with it.
  const move = (e: KeyboardEvent) => {
    const all = options_(list.current);
    const at = all.findIndex((el) => el === document.activeElement);
    const go = (i: number) => all[(i + all.length) % all.length]?.focus();

    if (e.key === "ArrowDown") go(at + 1);
    else if (e.key === "ArrowUp") go(at - 1);
    else if (e.key === "Home") go(0);
    else if (e.key === "End") go(all.length - 1);
    else if (e.key === "Tab") return close();
    else if (e.key.length === 1 && /\S/.test(e.key)) {
      const key = e.key.toLowerCase();
      const next = [...all.slice(at + 1), ...all.slice(0, at + 1)].find((o) => o.textContent?.trim().toLowerCase().startsWith(key));
      next?.focus();
    } else return;
    e.preventDefault();
  };

  return (
    <>
      <button
        ref={button}
        id={id}
        type="button"
        role="combobox"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        aria-label={ariaLabel}
        popoverTarget={listId}
        disabled={disabled}
        title={title}
        style={style}
        onKeyDown={openWith}
        className={clsx(
className ?? fieldClass)}
      >
        {children ?? (
          <>
            {current?.color && <Dot color={current.color} />}
            <span className="min-w-0 flex-1 truncate">{current?.label}</span>
            <ChevronDown size={14} aria-hidden="true" className={clsx("shrink-0 text-subtle transition-transform", open && "rotate-180")} />
          </>
        )}
      </button>
      <div
        ref={list}
        id={listId}
        popover="auto"
        role="listbox"
        aria-label={heading ?? "Options"}
        onKeyDown={move}
        style={place}
        className={clsx(
          "m-0 flex-col gap-0.5 overflow-y-auto overscroll-contain border border-line-strong bg-panel p-1.5 text-fg shadow-2xl [&:popover-open]:flex",
          "rounded-xl max-sm:w-auto max-sm:max-w-none max-sm:rounded-t-2xl max-sm:rounded-b-none max-sm:p-3 max-sm:pb-[max(12px,env(safe-area-inset-bottom))]",
          "max-sm:backdrop:bg-black/50",
        )}
      >
        {above}
        {heading && <p className="px-2 pt-1 pb-1.5 text-[12px] text-subtle max-sm:text-center max-sm:text-[13px]">{heading}</p>}
        {options.map((o) => {
          // Only the option that is the value: a menu of actions (value "") marks none.
          const selected = o.value === value;

          return (
            <button
              key={o.value}
              type="button"
              role="option"
              aria-selected={selected}
              disabled={o.disabled}
              onClick={() => choose(o)}
              className={clsx(
                "flex min-h-9 shrink-0 items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[13px] outline-none max-sm:min-h-12 max-sm:text-[15px]",
                "hover:bg-surface-2 focus-visible:bg-surface-2 disabled:opacity-50",
                selected ? "bg-surface-2 font-medium text-fg" : "text-fg-2",
              )}
            >
              {o.color && <Dot color={o.color} />}
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate">{o.label}</span>
                {o.description && <span className="text-[12px] font-normal text-muted max-sm:text-[13px]">{o.description}</span>}
              </span>
              {selected && <Check size={15} className="shrink-0 text-accent" aria-hidden="true" />}
            </button>
          );
        })}
      </div>
    </>
  );
}

/** The default button: a form field like the app's inputs. */
export const fieldClass =
  "flex h-10 w-full items-center gap-2 rounded-md border border-line-strong bg-surface px-3 text-left text-fg outline-none hover:border-[#4a4136] focus-visible:border-accent focus-visible:shadow-[0_0_0_3px_#ff7a2f33] disabled:opacity-60 max-sm:h-11";

export function Dot({ color }: { color: string }) {
  return <span aria-hidden="true" className="size-2 shrink-0 rounded-full" style={{ backgroundColor: color }} />;
}

function options_(list: HTMLElement | null): HTMLElement[] {
  return [...(list?.querySelectorAll<HTMLElement>("[role=option]:not(:disabled)") ?? [])];
}
