import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { useState } from "react";

import type { Effect, PluginInfo } from "../api";
import { pluginRemovalQuery, useRemovePlugin } from "../queries";
import { Dialog } from "./Dialog";
import { Button, ErrorText } from "./ui";

const effectWords: Record<Effect, string> = { breaks: "Breaks", disappears: "Goes", stays: "Stays" };

/** Asks before removing a plugin, showing each part it adds, where it is used and whether that breaks, goes or stays; what it kept is kept unless asked. */
export function RemovePluginDialog({ plugin, open, onClose, onRemoved }: { plugin: PluginInfo; open: boolean; onClose: () => void; onRemoved?: () => void }) {
  const report = useQuery({ ...pluginRemovalQuery(plugin.manifest.id), enabled: open });
  const remove = useRemovePlugin();
  const [deleteData, setDeleteData] = useState(false);
  const breaks = report.data?.parts.some((p) => p.effect === "breaks") ?? false;

  return (
    <Dialog open={open} onClose={onClose} title={`Remove ${plugin.manifest.name}?`}>
      <div className="flex flex-col gap-3 text-[13.5px]">
        {report.isPending && <p className="text-subtle">Looking where it is used…</p>}
        {report.data && (
          <ul aria-label="What removing it does" className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line">
            {report.data.parts.map((part) => (
              <li key={part.name} className="flex flex-col gap-1 px-3 py-2.5">
                <span className="flex items-start gap-2">
                  <span className={clsx("mt-px shrink-0 rounded px-1.5 font-mono text-[11px] font-semibold uppercase tracking-wide", part.effect === "breaks" ? "bg-danger/15 text-danger" : part.effect === "stays" ? "bg-working/15 text-working" : "bg-surface-2 text-subtle")}>
                    {effectWords[part.effect]}
                  </span>
                  <span className="min-w-0 flex-1">
                    <b className="font-semibold">{part.name}</b>
                    <span className="block text-[12.5px] text-subtle">{part.says}</span>
                  </span>
                </span>
                {part.uses.length > 0 && (
                  <ul className="flex flex-col gap-0.5 pl-[3.25rem] text-[12.5px]">
                    {part.uses.map((use) => (
                      <li key={use.label}>
                        {use.link ? (
                          <a href={use.link} className="text-accent hover:underline">
                            {use.label}
                          </a>
                        ) : (
                          use.label
                        )}
                      </li>
                    ))}
                  </ul>
                )}
              </li>
            ))}
          </ul>
        )}
        {report.data?.blocked && (
          <p role="alert" className="rounded-lg bg-danger/10 px-3 py-2 text-danger">
            {report.data.blocked}
          </p>
        )}
        {report.data?.keeps_data && (
          <label className="flex min-h-9 items-center gap-2 text-fg-2">
            <input type="checkbox" checked={deleteData} onChange={(e) => setDeleteData(e.target.checked)} className="accent-[var(--color-accent)]" />
            Also delete what it kept
          </label>
        )}
        {plugin.catalog && <p className="text-subtle">Stithy doesn't install it again; the marketplace offers it if you want it back.</p>}
        <ErrorText error={remove.error ?? report.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="danger" disabled={remove.isPending || !report.data || report.data.blocked !== undefined} onClick={() => remove.mutate({ id: plugin.manifest.id, deleteData }, { onSuccess: () => (onRemoved ?? onClose)() })}>
            {breaks ? "Remove anyway" : "Remove"}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
