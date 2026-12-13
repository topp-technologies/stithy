import { useId, useState, type KeyboardEvent } from "react";
import clsx from "clsx";
import { X } from "lucide-react";

const palette = ["#e5484d", "#f76b15", "#ffc53d", "#46a758", "#12a594", "#0090ff", "#3e63dd", "#8e4ec6", "#d6409f", "#8b8d98"];

/** Common labels get the color people expect. */
const known = new Map(Object.entries({
  bug: "#e5484d",
  feature: "#46a758",
  enhancement: "#46a758",
  docs: "#0090ff",
  documentation: "#0090ff",
  security: "#f76b15",
  design: "#3e63dd",
  performance: "#12a594",
}));

/** "type::bug" → ["type", "bug"]; plain labels have no scope. */
export function labelParts(label: string): [scope: string | null, value: string] {
  const at = label.indexOf("::");

  return at > 0 && at < label.length - 2 ? [label.slice(0, at), label.slice(at + 2)] : [null, label];
}

/** A stable color per label, or per scope for scoped labels. */
export function labelColor(label: string): string {
  const key = (labelParts(label)[0] ?? label).toLowerCase();

  const color = known.get(key);

  if (color) return color;
  let h = 0;

  for (const c of key) h = (h * 31 + c.charCodeAt(0)) >>> 0;

  return palette[h % palette.length]!;
}

export function LabelPill({ label, onRemove, className, noun = "label" }: { label: string; onRemove?: () => void; className?: string; /** What it is called in "Remove …". */ noun?: string }) {
  const [scope, value] = labelParts(label);
  const color = labelColor(label);

  const remove = onRemove && (
    <button
      type="button"
      aria-label={`Remove ${noun} ${label}`}
      onClick={onRemove}
      // On a phone the tap area reaches past the small chip.
      className="relative -mr-1 flex size-4 items-center justify-center rounded-full text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-6 max-sm:before:absolute max-sm:before:-inset-2 max-sm:before:content-['']"
    >
      <X size={11} aria-hidden="true" />
    </button>
  );

  if (scope) {
    return (
      <span
        title={label}
        className={clsx(
          "inline-flex max-w-full min-w-0 items-stretch overflow-hidden rounded-full border text-[11px] leading-[18px]",
          className,
        )}
        style={{ borderColor: `${color}99` }}
      >
        <span className="flex shrink-0 items-center px-1.5 text-fg" style={{ background: `${color}33` }}>
          {scope}
        </span>
        <span className="flex min-w-0 items-center gap-1 px-1.5 text-fg-2">
          <span className="truncate">{value}</span>
          {remove}
        </span>
      </span>
    );
  }

  return (
    <span
      title={label}
      className={clsx(
        "inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-full border border-line-strong px-2 text-[11px] leading-[18px] text-fg-2",
        className,
      )}
    >
      <span className="size-1.5 shrink-0 rounded-full" style={{ background: color }} aria-hidden="true" />
      <span className="truncate">{value}</span>
      {remove}
    </span>
  );
}

export function LabelList({ labels, className }: { labels: string[]; className?: string }) {
  if (!labels.length) return null;

  return (
    <ul aria-label="Labels" className={clsx("flex flex-wrap gap-1", className)}>
      {labels.map((l) => (
        <li key={l} className="min-w-0">
          <LabelPill label={l} />
        </li>
      ))}
    </ul>
  );
}

/**
 * Pills with a text box: Enter or a comma adds what's typed, Backspace in the
 * empty box removes the last one. While it has the focus, a list below offers
 * the `suggestions` (labels used elsewhere) that match what's typed, and to
 * create a new one: arrows move in it, Enter or a click takes one.
 */
export function LabelEditor({
  id,
  value,
  onChange,
  suggestions = [],
  noun,
}: {
  id?: string;
  value: string[];
  onChange: (labels: string[]) => void;
  suggestions?: string[];
  /** What one is called in "Remove …" (default: label). */
  noun?: string;
}) {
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const listId = useId();
  const name = noun ?? "label";
  const has = (l: string) => value.some((v) => v.toLowerCase() === l.toLowerCase());
  const typed = text.trim();
  const matching = suggestions.filter((s, i, all) => !has(s) && all.indexOf(s) === i && s.toLowerCase().includes(typed.toLowerCase()));
  const known = typed && suggestions.some((s) => s.toLowerCase() === typed.toLowerCase());
  // What the list offers: a new one first when it's typed and not there yet.
  const options = [...(typed && !known && !has(typed) ? [{ label: typed, fresh: true }] : []), ...matching.map((label) => ({ label, fresh: false }))];
  const shown = open && options.length > 0;
  const at = Math.min(active, options.length - 1);

  const add = (raw: string) => {
    const fresh = raw
      .split(",")
      .map((l) => l.trim())
      .filter((l, i, all) => l && !has(l) && all.findIndex((x) => x.toLowerCase() === l.toLowerCase()) === i);

    if (fresh.length) onChange([...value, ...fresh]);
    setText("");
    setActive(0);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setOpen(true);

      if (options.length) setActive((at + (e.key === "ArrowDown" ? 1 : options.length - 1)) % options.length);
    } else if (e.key === "Enter" && shown) {
      e.preventDefault();
      add(options[at]!.label);
    } else if ((e.key === "Enter" || e.key === ",") && typed) {
      e.preventDefault();
      add(text);
    } else if (e.key === "Escape" && shown) {
      // Closes the list, not the dialog around it.
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    } else if (e.key === "Backspace" && !text && value.length) {
      onChange(value.slice(0, -1));
    }
  };

  return (
    <div className="flex flex-col gap-1">
      <div className="flex min-h-9 flex-wrap items-center gap-1 rounded-lg border border-line-strong bg-surface px-2 py-1.5 focus-within:border-accent focus-within:shadow-[0_0_0_3px_#ff7a2f33]">
        {value.map((l) => (
          <LabelPill key={l} label={l} noun={noun} onRemove={() => onChange(value.filter((v) => v !== l))} />
        ))}
        <input
          id={id}
          role="combobox"
          aria-expanded={shown}
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={shown ? `${listId}-${at}` : undefined}
          autoComplete="off"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setActive(0);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          onClick={() => setOpen(true)}
          onKeyDown={onKeyDown}
          onBlur={() => {
            setOpen(false);

            if (typed) add(text);
          }}
          // With labels, still a word: on a line of its own under them it looked like an empty row.
          placeholder={value.length ? "Add…" : `Add a ${name}…`}
          className="min-w-24 flex-1 bg-transparent text-[13px] text-fg outline-none placeholder:text-subtle max-sm:min-h-8"
        />
      </div>
      {shown && (
        <ul id={listId} role="listbox" aria-label={`${name[0]!.toUpperCase()}${name.slice(1)}s to pick`} className="flex max-h-48 flex-col overflow-y-auto rounded-lg border border-line-strong bg-panel p-1 shadow-[0_8px_24px_#0008]">
          {options.map((o, i) => (
            <li
              key={`${o.fresh}:${o.label}`}
              id={`${listId}-${i}`}
              role="option"
              aria-selected={i === at}
              // Keeps the focus in the box, so it stays open for the next one.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => add(o.label)}
              onMouseMove={() => setActive(i)}
              className={clsx("flex min-h-8 cursor-pointer items-center gap-2 rounded-md px-2 text-[13px] max-sm:min-h-11", i === at && "bg-surface-2")}
            >
              {o.fresh ? (
                <span className="text-fg-2">
                  Create <LabelPill label={o.label} className="ml-1" />
                </span>
              ) : (
                <LabelPill label={o.label} />
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
