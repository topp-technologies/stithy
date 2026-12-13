import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, Play } from "lucide-react";

import { api } from "../../api";
import type { Automation, AutomationRun } from "./types";
import { triggerOf, triggersOf } from "./flow";
import { AddMenu, spotOf, type MenuSpot } from "../../components/flow/AddMenu";
import { kindIcon } from "../../flowIcons";
import { groupTone } from "../../components/flow/Inspector";
import { triggerText } from "./Fields";
import { Dialog } from "../../components/Dialog";
import { Button, ErrorText, Field, Textarea } from "../../components/ui";

// Run now: as one of its triggers (a menu when it has several). It asks first
// where there's something to say: the text a trigger "By hand" asks for, a
// sample of what a webhook or an issue would bring (optional), or that it's
// paused.

interface Asking {
  trigger: string;
  /** What a trigger "By hand" asks for: needed. */
  ask?: string;
  /** A webhook's or an issue's: a sample input may be given. */
  sample?: string;
}

export function RunNow({
  automation: a,
  disabled,
  title,
  icon = false,
  onStarted,
}: {
  automation: Automation;
  disabled?: boolean;
  title?: string;
  /** With the play icon (the editor's bar). */
  icon?: boolean;
  onStarted?: (run: AutomationRun) => void;
}) {
  const qc = useQueryClient();
  const triggers = triggersOf(a.flow);
  const [asking, setAsking] = useState<Asking | null>(null);
  const [menu, setMenu] = useState<MenuSpot | null>(null);
  const [input, setInput] = useState("");
  const running = a.last_run?.state === "running";

  const run = useMutation({
    mutationFn: (body: { trigger?: string; input?: string }) => api<AutomationRun>(`/automations/${a.id}/run`, { method: "POST", body }),
    onSuccess: (run) => {
      setAsking(null);
      setInput("");
      onStarted?.(run);
    },
    onSettled: () => void qc.invalidateQueries({ queryKey: ["automations", a.project_id] }),
  });

  const start = (id: string | undefined) => {
    const node = triggers.find((t) => t.id === id) ?? triggers[0];
    const trigger = node && triggerOf(node);

    if (!node || !trigger) return;
    const ask = trigger.type === "manual" ? trigger.ask?.trim() : undefined;
    const sample = trigger.type === "webhook" ? "What the webhook is called with" : trigger.type === "issue" ? "The issue's text" : undefined;

    if (ask || sample || !a.enabled) setAsking({ trigger: node.id, ask, sample });
    else run.mutate(id ? { trigger: id } : {});
  };

  // A menu entry by what it is: "By hand, asking “The bug report”", "Mondays at 09:00".
  const entry = (t: (typeof triggers)[number]) => t.label?.trim() || triggerText(triggerOf(t));

  const label = running ? "Running…" : "Run now";
  const off = disabled || run.isPending || running;
  const why = running ? "It's running; a new run waits until it's done" : title;

  return (
    <>
      {triggers.length > 1 ? (
        <Button variant="ghost" disabled={off} title={why} aria-haspopup="menu" onClick={(e) => setMenu(spotOf(e))}>
          {icon && <Play size={15} aria-hidden="true" />} {label} <ChevronDown size={14} aria-hidden="true" />
        </Button>
      ) : (
        <Button variant="ghost" disabled={off || !triggers[0]} title={why} onClick={() => start(undefined)}>
          {icon && <Play size={15} aria-hidden="true" />} {label}
        </Button>
      )}
      {menu && (
        <AddMenu
          at={menu}
          label="Run now"
          groups={[{ title: "Run now, as if", items: triggers.map((t) => ({ value: t.id, label: entry(t), icon: kindIcon(t.type), tone: groupTone.trigger, round: true })) }]}
          onPick={(id) => {
            setMenu(null);
            start(id);
          }}
          onClose={() => setMenu(null)}
        />
      )}
      {!asking && <ErrorText error={run.error} />}
      <Dialog open={asking !== null} onClose={() => setAsking(null)} title={`Run ${a.name}`}>
        {asking && (
          <form
            className="flex flex-col gap-3"
            onSubmit={(e) => {
              e.preventDefault();
              run.mutate({ trigger: asking.trigger, input: input.trim() ? input : undefined });
            }}
          >
            {!a.enabled && <p className="text-[13px] text-fg-2">It's paused: this runs it once, and it stays paused.</p>}
            {asking.ask && (
              <Field label={asking.ask} htmlFor="automation-run-input" hint="Needed to run it: it is the run's input, {{input}} in its steps.">
                <Textarea id="automation-run-input" value={input} onChange={(e) => setInput(e.target.value)} rows={6} required autoFocus />
              </Field>
            )}
            {asking.sample && (
              <Field label={`${asking.sample} (optional)`} htmlFor="automation-run-input" hint="A sample to try it with: the run's input, {{input}} in its steps. Empty, it runs without one.">
                <Textarea id="automation-run-input" value={input} onChange={(e) => setInput(e.target.value)} rows={6} autoFocus className="font-mono text-[12.5px]" />
              </Field>
            )}
            <ErrorText error={run.error} />
            <div className="flex justify-end gap-2">
              <Button type="button" onClick={() => setAsking(null)}>
                Cancel
              </Button>
              <Button type="submit" variant="primary" disabled={(!!asking.ask && !input.trim()) || run.isPending}>
                Run
              </Button>
            </div>
          </form>
        )}
      </Dialog>
    </>
  );
}
