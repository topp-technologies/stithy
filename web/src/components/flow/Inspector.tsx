import { useState } from "react";
import clsx from "clsx";
import { Plus, Trash2, X, type LucideIcon } from "lucide-react";

import type { FlowOutcome } from "../../gen";
import { outcomeLabel, outcomeTone } from "../../flowOutcome";
import { Button } from "../ui";
import { AddMenu, spotOf, type AddGroup, type MenuSpot } from "./AddMenu";

// The inspector's frame and the parts both flow editors share: the header,
// "Goes on to" by each outcome, a connection's panel, and deleting.

/** The background and colour of a node's icon, by its group. */
export const groupTone = {
  trigger: "bg-waiting-soft text-waiting",
  action: "bg-working-soft text-working",
  move: "bg-[#13281f] text-done",
  gate: "bg-[#3a2a14] text-[#e6c16a]",
} as const;

export function CloseButton({ onClose }: { onClose: () => void }) {
  return (
    <button
      type="button"
      aria-label="Close"
      onClick={onClose}
      className="flex size-8 shrink-0 items-center justify-center rounded-md text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-10"
    >
      <X size={16} aria-hidden="true" />
    </button>
  );
}

/** The panel: a header with the node's icon and what it is, then its settings, scrolling. */
export function InspectorPanel({
  title,
  icon: Icon,
  tone,
  round,
  onClose,
  children,
}: {
  title: string;
  icon?: LucideIcon;
  tone?: string;
  round?: boolean;
  onClose: () => void;
  children: React.ReactNode;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex items-center gap-2 border-b border-line px-4 py-2.5">
        <h2 className="flex min-w-0 flex-1 items-center gap-2 text-[13px] font-semibold">
          {Icon && (
            <span className={clsx("flex size-7 shrink-0 items-center justify-center", round ? "rounded-full" : "rounded-md", tone)}>
              <Icon size={14} aria-hidden="true" />
            </span>
          )}
          <span className="truncate">{title}</span>
        </h2>
        <CloseButton onClose={onClose} />
      </header>
      <div className="flex min-h-0 flex-col gap-4 overflow-auto p-4 pb-[calc(env(safe-area-inset-bottom)+16px)]">{children}</div>
    </div>
  );
}

/** "After A, if it fails, comes B.", and taking the connection away. */
export function ConnectionPanel({ from, to, on, onRemove, onClose, readOnly }: { from: string; to: string; on: FlowOutcome; onRemove: () => void; onClose: () => void; readOnly?: boolean }) {
  return (
    <InspectorPanel title="Connection" onClose={onClose}>
      {/* Which way the step ended, as its circle says: "Then", "If it fails", "Yes", "No". */}
      <p className="text-fg-2">
        After <b className="font-medium">{from}</b>, by{" "}
        <span className="rounded-full border px-1.5 text-[12px] whitespace-nowrap" style={{ color: outcomeTone(on), borderColor: outcomeTone(on) }}>
          {outcomeLabel(on)}
        </span>
        , comes <b className="font-medium">{to}</b>.
      </p>
      {!readOnly && <DeleteButton onClick={onRemove}>Remove the connection</DeleteButton>}
    </InspectorPanel>
  );
}

/** A quiet red button at the end of the panel: deleting the step, the trigger, or a connection. */
export function DeleteButton({ onClick, children }: { onClick: () => void; children: React.ReactNode }) {
  return (
    <Button variant="ghost" className="self-start text-danger" onClick={onClick}>
      <Trash2 size={15} aria-hidden="true" /> {children}
    </Button>
  );
}

export interface Target {
  id: string;
  label: string;
}

/**
 * Where a node goes on to, by each way it can end: what's connected (with ×
 * to take it away), and Add for a new step or one that's already there.
 */
export function GoesOnTo({
  self,
  outcomes,
  targets,
  groups,
  onOpen,
  onRemove,
  onPick,
  empty,
  readOnly,
  labelOf = outcomeLabel,
}: {
  /** The node itself, which a loop can go back to ("again"). */
  self: string;
  /** An outcome in words; a decision names its ways itself. */
  labelOf?: (on: FlowOutcome) => string;
  outcomes: FlowOutcome[];
  targets: (on: FlowOutcome) => Target[];
  /** What Add offers after this outcome: new steps, then existing ones as "to:<id>". */
  groups: (on: FlowOutcome) => AddGroup[];
  onOpen: (id: string) => void;
  onRemove: (on: FlowOutcome, id: string) => void;
  onPick: (on: FlowOutcome, value: string) => void;
  /** What happens when nothing is connected after this outcome. */
  empty: (on: FlowOutcome) => string;
  readOnly?: boolean;
}) {
  const [menu, setMenu] = useState<{ on: FlowOutcome; at: MenuSpot } | null>(null);

  if (!outcomes.length) return null;

  return (
    <section aria-label="Goes on to" className="flex flex-col gap-3 border-t border-line pt-3">
      <h3 className="text-[13px] font-semibold">Goes on to</h3>
      {outcomes.map((on) => {
        const label = labelOf(on);
        const wired = targets(on);

        return (
          <div key={on} role="group" aria-label={label} className="flex flex-col gap-1.5">
            <p className="flex items-center gap-1.5 text-[12px] text-subtle">
              <span aria-hidden="true" className="size-2 rounded-full" style={{ background: outcomeTone(on) }} />
              {label}
            </p>
            {wired.length === 0 && <p className="text-[12.5px] text-subtle">{empty(on)}</p>}
            {wired.length > 1 && <p className="text-[12.5px] text-subtle">These run side by side, each at the same time.</p>}
            {wired.map((t) => (
              <div key={t.id} className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => onOpen(t.id)}
                  className="min-w-0 flex-1 truncate rounded-md bg-surface-2 px-2.5 py-1.5 text-left text-[13px] hover:text-accent max-sm:py-2.5"
                >
                  {t.id === self ? `${t.label} (again)` : t.label}
                </button>
                {!readOnly && (
                  <button
                    type="button"
                    aria-label={`Don't go on to ${t.label}`}
                    onClick={() => onRemove(on, t.id)}
                    className="rounded-md p-1.5 text-subtle hover:bg-surface-2 hover:text-danger max-sm:p-2.5"
                  >
                    <X size={14} aria-hidden="true" />
                  </button>
                )}
              </div>
            ))}
            {!readOnly && (
              <button
                type="button"
                aria-label={wired.length ? `Add a step alongside: ${label.toLowerCase()}` : `Add where it goes on to: ${label.toLowerCase()}`}
                title={wired.length ? "Another step that runs at the same time as the one above" : undefined}
                aria-haspopup="menu"
                onClick={(e) => setMenu({ on, at: spotOf(e) })}
                className="flex items-center gap-1.5 self-start rounded-md border border-dashed border-line-strong px-2.5 py-1 text-[12.5px] text-subtle hover:border-accent hover:text-fg max-sm:py-2"
              >
                <Plus size={13} aria-hidden="true" /> {wired.length ? "Add alongside" : "Add"}
              </button>
            )}
          </div>
        );
      })}
      {menu && (
        <AddMenu
          at={menu.at}
          label={targets(menu.on).length ? `${labelOf(menu.on)}, also go on to` : `${labelOf(menu.on)}, go on to`}
          groups={groups(menu.on)}
          onPick={(v) => {
            setMenu(null);
            onPick(menu.on, v);
          }}
          onClose={() => setMenu(null)}
        />
      )}
    </section>
  );
}
