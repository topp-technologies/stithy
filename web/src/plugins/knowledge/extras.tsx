import type { ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";

import { Button } from "../../components/ui";
import { frame } from "../frame";
import type { Knowledge, PanelOpen } from "./types";

/** What other plugins add to an entry's card. */
export interface EntryExtras {
  /** Beside its title (who sees it, where it is shared). */
  note?: ReactNode;
  /** With its buttons. */
  actions?: ReactNode;
  /** Why it can't be edited here. */
  blocked?: string | null;
  /** Whose entries "K8" in its text means (a shared copy's: the project it comes from). */
  linksTo?: string | null;
}

/** What other plugins add to the entry (their `panels` hook): lines, and buttons; either may open a dialog of theirs, after which the list is asked again. */
export function useExtras(projectId: string, entry: Knowledge): EntryExtras {
  const qc = useQueryClient();
  const panels = entry.panels ?? [];

  if (panels.length === 0) return {};

  const open = (o: PanelOpen) => void frame().dialog(o).finally(() => void qc.invalidateQueries({ queryKey: ["knowledge", projectId] }));
  const lines = panels.filter((p) => p.button === undefined);
  const buttons = panels.filter((p) => p.button !== undefined);

  return {
    note: lines.length > 0 && (
      <span className="flex flex-wrap gap-1">
        {lines.map((p) => {
          const label = `${p.title ?? ""}: ${p.text ?? ""}`;
          const chip = "max-w-64 truncate rounded border border-line px-1.5 py-0.5 text-[11px] text-muted";
          const go = p.open ? () => open(p.open!) : p.link ? () => void frame().go(p.link!) : null;

          return go ? (
            <button key={p.title} type="button" title={label} onClick={go} className={`${chip} hover:bg-surface-2`}>
              {label}
            </button>
          ) : (
            <span key={p.title} className={chip}>
              {label}
            </span>
          );
        })}
      </span>
    ),
    actions: buttons.length > 0 && (
      <>
        {buttons.map((p) => (
          <Button key={p.button} variant="ghost" onClick={() => p.open && open(p.open)} disabled={!p.open}>
            {p.button}
          </Button>
        ))}
      </>
    ),
  };
}
