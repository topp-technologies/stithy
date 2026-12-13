import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { Check, ChevronDown, LoaderCircle } from "lucide-react";

import type { AgentSession, HarnessId } from "../api";
import { harnessDescriptor, harnessName } from "../harness";
import { chosenModes, modeLabel, switchModes } from "../modes";
import { useSetMode } from "../queries";
import { Field, Select } from "./ui";

/**
 * The agent's mode (Claude Code's permission modes, pi's default and plan),
 * switchable while it runs: a chip that opens the list of modes (a sheet
 * from the bottom on phones).
 */
export function ModePicker({ session }: { session: AgentSession }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const setMode = useSetMode();
  const modes = switchModes(session.harness, session.chat);
  const current = modes.find((m) => m.id === session.permission_mode);
  const Icon = current?.icon;

  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>("[aria-checked=true], [role=menuitemradio]")?.focus();
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);

    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  const choose = (mode: string) => {
    setOpen(false);

    if (mode !== session.permission_mode) setMode.mutate({ id: session.id, mode });
  };

  return (
    <div className="flex min-w-0 items-center gap-2">
    <div ref={root} className="relative">
      <button
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className={clsx(
          "flex h-8 items-center gap-1.5 rounded-lg px-2 text-[12.5px] whitespace-nowrap hover:bg-surface-2 max-sm:h-10",
          setMode.error ? "text-danger" : "text-muted",
        )}
      >
        {setMode.isPending ? (
          <LoaderCircle size={14} className="animate-spin" aria-hidden="true" />
        ) : (
          Icon && <Icon size={14} className={current.color} aria-hidden="true" />
        )}
        <span>Mode: {modeLabel(session.permission_mode) ?? "unknown"}</span>
        <ChevronDown size={13} aria-hidden="true" />
      </button>
      {open && (
        <>
          <div className="fixed inset-0 z-40 bg-black/50 sm:hidden" aria-hidden="true" onClick={() => setOpen(false)} />
          <div
            role="menu"
            aria-label="Mode"
            className={clsx(
              "z-50 flex flex-col gap-1 border border-line-strong bg-panel p-1.5 shadow-2xl",
              "absolute bottom-full left-0 mb-1 w-80 rounded-xl",
              "max-sm:fixed max-sm:inset-x-0 max-sm:bottom-0 max-sm:mb-0 max-sm:w-auto max-sm:rounded-t-2xl max-sm:rounded-b-none max-sm:p-3 max-sm:pb-[max(12px,env(safe-area-inset-bottom))]",
            )}
          >
            <p className="px-2 pt-1 pb-1.5 text-[12px] text-subtle max-sm:text-center max-sm:text-[13px]">
              How the agent works on changes
            </p>
            {modes.map((m) => {
              const selected = m.id === session.permission_mode;

              return (
                <button
                  key={m.id}
                  type="button"
                  role="menuitemradio"
                  aria-checked={selected}
                  onClick={() => choose(m.id)}
                  className="flex min-h-12 items-center gap-3 rounded-lg px-2.5 py-2 text-left outline-none hover:bg-surface-2 focus-visible:bg-surface-2 max-sm:min-h-14 max-sm:bg-surface"
                >
                  <m.icon size={18} className={clsx("shrink-0", m.color)} aria-hidden="true" />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className={clsx("text-[14px]", selected ? "text-accent" : "text-fg")}>{m.label}</span>
                    <span className="text-[12.5px] text-muted">{m.description}</span>
                  </span>
                  {selected && <Check size={16} className="shrink-0 text-accent" aria-hidden="true" />}
                </button>
              );
            })}
          </div>
        </>
      )}
    </div>
      {setMode.error && (
        <span role="alert" className="min-w-0 truncate text-[12px] text-danger" title={setMode.error.message}>
          {setMode.error.message}
        </span>
      )}
    </div>
  );
}

/** The mode to start an agent in; empty: the profile's, else the harness's default. */
export function ModeSelect({
  id,
  harness,
  chat = false,
  value,
  onChange,
}: {
  id: string;
  harness: HarnessId;
  /** The session will be a chat, with Stithy's four modes. */
  chat?: boolean;
  value: string;
  onChange: (mode: string) => void;
}) {
  return (
    <Select id={id} value={value} onChange={(e) => onChange(e.target.value)}>
      {/* Not a mode of its own: the profile's, else what the harness itself is set to (often Auto). */}
      <option value="">Default: the profile's, else as {harnessName(harness)} is set</option>
      {/* The harness's own default mode is what "Default" gives. */}
      {chosenModes(harness, chat).map((m) => (
          <option key={m.id} value={m.id}>
            {m.label}: {m.description.toLowerCase()}
          </option>
        ))}
    </Select>
  );
}

/** Whether a session of a harness that can be both runs in a terminal or as a chat; nothing for the others. */
export function RunsAsSelect({ id, harness, terminal, onChange }: { id: string; harness: HarnessId; terminal: boolean; onChange: (terminal: boolean) => void }) {
  if (!harnessDescriptor(harness)?.chat) return null;

  return (
    <Field label="Runs as" htmlFor={id} hint="A chat needs no terminal; a terminal you can attach to, also over SSH.">
      <Select id={id} value={terminal ? "terminal" : "chat"} onChange={(e) => onChange(e.target.value === "terminal")}>
        <option value="chat">A chat</option>
        <option value="terminal">A terminal</option>
      </Select>
    </Field>
  );
}
