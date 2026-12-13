import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";

import type { ReactNode } from "react";

import type { HeldValue, Task } from "../api";
import { upstreamQuery, useSettleUpstream } from "../queries";
import { Button, ErrorText } from "./ui";

/** What the tracker has, in a line: its title, the start of its description, or who it's assigned to. */
function theirs(h: HeldValue, tracker: string): ReactNode {
  if (h.field === "assignee")
    return h.value ? (
      <>
        On {tracker} it's assigned to <span className="text-fg">{h.value}</span>
      </>
    ) : (
      `On ${tracker} it's unassigned, or assigned to someone who isn't here`
    );
  const line = h.value.split("\n").find((l) => l.trim()) ?? "";
  const text = h.field === "description" ? (line ? `“${line.length > 120 ? `${line.slice(0, 120)}…` : line}”` : "empty") : `“${h.value}”`;

  return (
    <>
      The {h.field} on {tracker}: <span className="text-fg">{text}</span>
    </>
  );
}

/**
 * What the task's tracker changed while the task had its own value (an edit
 * here wins): take theirs, or keep this one. Nothing when nothing is held.
 */
export function UpstreamHeld({ task }: { task: Task }) {
  const upstream = useQuery({ ...upstreamQuery(task.id), enabled: !!task.external_ref }).data;
  const settle = useSettleUpstream(task.id);

  if (!upstream || upstream.held.length === 0) return null;

  return (
    <section
      aria-label="Changed upstream"
      className="flex flex-col gap-2 rounded-xl border border-waiting/40 bg-waiting-soft px-3.5 py-3 text-[13px]"
    >
      <h2 className="flex items-center gap-2 font-mono text-[11px] font-medium tracking-[0.1em] text-waiting">
        <RefreshCw size={12} aria-hidden="true" />
        CHANGED ON {upstream.key}
      </h2>
      <p className="text-muted">Edited here, so the task kept its own. Take the tracker's to follow it again.</p>
      <ul className="flex flex-col gap-2">
        {upstream.held.map((h) => (
          <li key={h.field} className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
            <span className="min-w-0 flex-1 break-words">{theirs(h, upstream.source_name)}</span>
            <span className="flex shrink-0 gap-1.5">
              <Button
                className="min-h-8 px-2.5 text-[13px]"
                disabled={settle.isPending}
                onClick={() => settle.mutate({ field: h.field, take: true })}
              >
                Take theirs
              </Button>
              <Button
                className="min-h-8 px-2.5 text-[13px]"
                variant="ghost"
                disabled={settle.isPending}
                onClick={() => settle.mutate({ field: h.field, take: false })}
              >
                Keep mine
              </Button>
            </span>
          </li>
        ))}
      </ul>
      <ErrorText error={settle.error} />
    </section>
  );
}
