import clsx from "clsx";
import { Children, Fragment, isValidElement, useEffect, useRef } from "react";
import type { ButtonHTMLAttributes, ChangeEvent, InputHTMLAttributes, ReactNode, SelectHTMLAttributes, TextareaHTMLAttributes } from "react";

import { Link } from "@tanstack/react-router";

import { ApiError } from "../api";
import { Dropdown, fieldClass, type DropdownOption } from "./Dropdown";
import { Logo } from "./Logo";
import { ProjectSwitcher } from "./ProjectSwitcher";
import { RefusalNotice } from "./Refusal";
import { num, text } from "../parse";

export function Button({
  variant = "secondary",
  className,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: "primary" | "secondary" | "ghost" | "danger" }) {
  return (
    <button
      type="button"
      {...props}
      className={clsx(
        "inline-flex min-h-9 items-center justify-center gap-1.5 rounded-md px-3.5 text-[14px] font-medium disabled:opacity-50 max-sm:min-h-11",
        variant === "primary" && "bg-accent font-bold text-on-accent hover:brightness-110",
        variant === "secondary" && "border border-line-strong bg-surface text-fg-2 hover:bg-surface-2",
        variant === "ghost" && "text-muted hover:bg-surface-2 hover:text-fg",
        variant === "danger" && "border border-[#5a2a2a] bg-[#2a1515] text-[#ff9b9b] hover:bg-[#3a1a1a]",
        className,
      )}
    />
  );
}

export function Field({ label, htmlFor, hint, children }: { label: string; htmlFor: string; hint?: string; children: ReactNode }) {
  return (
    // In a grid, no wider than its column: a long choice is cut, not the dialog.
    <div className="flex min-w-0 flex-col gap-1.5">
      <label htmlFor={htmlFor} className="text-subtle">
        {label}
      </label>
      {children}
      {hint && <p className="text-[12px] text-subtle">{hint}</p>}
    </div>
  );
}

const inputClass =
  "w-full rounded-md border border-line-strong bg-surface px-3 text-fg outline-none placeholder:text-subtle focus:border-accent focus:shadow-[0_0_0_3px_#ff7a2f33]";

export function Input(props: InputHTMLAttributes<HTMLInputElement>) {
  return <input {...props} className={clsx(inputClass, "h-10 max-sm:h-11", props.className)} />;
}

export function Textarea(props: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea {...props} className={clsx(inputClass, "py-2 leading-relaxed", props.className)} />;
}

/**
 * A select written like a native one, with `<option>` children and an
 * onChange that reads `e.target.value`, shown as the app's Dropdown.
 */
export function Select({ id, value, onChange, disabled, title, children, className, "aria-label": ariaLabel }: SelectHTMLAttributes<HTMLSelectElement>) {
  const options = optionsOf(children);

  return (
    <Dropdown
      id={id}
      value={String(value ?? "")}
      options={options}
      disabled={disabled}
      title={title}
      aria-label={ariaLabel}
      className={clsx(fieldClass, "min-w-0", className)}
      // SAFETY: Select's callers read only `target.value` and `currentTarget.value` of the event.
      onChange={(v) => onChange?.({ target: { value: v }, currentTarget: { value: v } } as ChangeEvent<HTMLSelectElement>)}
    />
  );
}

function optionsOf(children: ReactNode): DropdownOption[] {
  return Children.toArray(children).flatMap((child): DropdownOption[] => {
    if (!isValidElement<{ value?: string | number; children?: ReactNode; disabled?: boolean; title?: string }>(child)) return [];

    if (child.type === Fragment) return optionsOf(child.props.children);

    if (child.type !== "option") return [];
    const label = textOf(child.props.children);

    // An option's title is shown under it in the list.
    return [{ value: String(child.props.value ?? label), label, disabled: child.props.disabled, description: child.props.title }];
  });
}

function textOf(node: ReactNode): string {
  const plain = text(node) ?? num(node);

  if (plain !== undefined) return String(plain);

  if (Array.isArray(node)) return node.map(textOf).join("");

  return "";
}

/** `onForce`/`onDismiss`: for a move the gates refused, "Move anyway" (owners) and closing it. */
export function ErrorText({ error, onForce, onDismiss, busy }: { error: unknown; onForce?: () => void; onDismiss?: () => void; busy?: boolean }) {
  const shown = useRef<HTMLParagraphElement>(null);
  const message = error ? (error instanceof ApiError ? error.message : "Something went wrong.") : null;

  // On a long form the error can show out of sight, below the fields.
  useEffect(() => {
    if (message) shown.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [message, error]);

  if (!error) return null;
  const refusal = error instanceof ApiError ? error.refusal : undefined;

  if (refusal) return <RefusalNotice refusal={refusal} onForce={onForce} onDismiss={onDismiss} busy={busy} />;

  return (
    <p ref={shown} role="alert" className="rounded-lg bg-[#2a1416] px-3 py-2 text-[#f2a7a7]">
      {message}
    </p>
  );
}

/**
 * `leading`: shown before the title, e.g. a back button. `appTitle`: the title
 * names an app: on a phone the bottom bar already shows it, so only screen readers get it there;
 * a desktop shows it, so the header doesn't start empty. Without one, phones
 * (which have no top bar) get a row above it with the logo, leading to all
 * projects, and the project picker.
 */
export function PageHeader({
  title,
  leading,
  appTitle,
  phoneAction,
  aside,
  children,
}: {
  title: ReactNode;
  leading?: ReactNode;
  appTitle?: boolean;
  /** On a phone, in the top row beside the project picker (e.g. the assistant), not floating over the page. */
  phoneAction?: ReactNode;
  /** At the end of the row; on a phone without a back button, in the top row beside the project picker (a plugin page's puzzle piece). */
  aside?: ReactNode;
  children?: ReactNode;
}) {
  // On phones an app page without controls has nothing left for its own row (a back button is one).
  const empty = appTitle && !children && !leading;

  return (
    <header className="border-b border-line">
      {/* On a phone the bottom bar names the page; the heading is for screen readers there. */}
      {appTitle && <h1 className="sr-only sm:hidden">{title}</h1>}
      {!leading && (
        <div className="flex min-h-13 items-center gap-2 py-1 pr-4 pl-3 sm:hidden">
          <Link to="/projects" aria-label="All projects" className="flex min-h-11 shrink-0 items-center gap-2 px-1">
            <Logo className="size-[24px]" />
            <span className="font-wordmark text-[19px] font-extrabold tracking-[0.03em] uppercase">stithy</span>
          </Link>
          <div className="ml-auto flex min-w-0 items-center gap-2">
            {phoneAction}
            {aside}
            <ProjectSwitcher />
          </div>
        </div>
      )}
      <div
        className={clsx(
          "flex min-h-13 flex-wrap items-center gap-2 py-2 pr-4 sm:pr-5",
          leading ? "pl-3 sm:pl-5" : "pl-4 sm:pl-5",
          !leading && "max-sm:border-t max-sm:border-line",
          empty && "max-sm:hidden",
        )}
      >
        {leading}
        {appTitle ? <h1 className="mr-auto text-[15px] font-semibold max-sm:hidden">{title}</h1> : <h1 className="mr-auto text-[15px] font-semibold">{title}</h1>}
        {children}
        {aside && <span className={clsx("flex", !leading && "max-sm:hidden")}>{aside}</span>}
      </div>
    </header>
  );
}

/**
 * A title with `code` in backticks, as trackers write them ("`list` breaks on an empty file"):
 * the code as code, without the backticks. Everything else stays plain text.
 */
export function TitleText({ text }: { text: string }) {
  const parts = text.split(/(`[^`\n]+`)/);

  if (parts.length === 1) return <>{text}</>;

  return (
    <>
      {parts.map((part, i) =>
        part.length > 2 && part.startsWith("`") && part.endsWith("`") ? (
          <code key={i} className="rounded bg-surface-2 px-1 py-px font-mono text-[0.9em]">
            {part.slice(1, -1)}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

/** "just now" or "5m ago". */
export function ago(unix: number): string {
  const t = timeAgo(unix);

  return t === "now" ? "just now" : `${t} ago`;
}

export function timeAgo(unix: number): string {
  const s = Math.max(0, Math.floor(Date.now() / 1000) - unix);

  if (s < 60) return "now";

  if (s < 3600) return `${Math.floor(s / 60)}m`;

  if (s < 86400) return `${Math.floor(s / 3600)}h`;

  return `${Math.floor(s / 86400)}d`;
}
