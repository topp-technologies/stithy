import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronRight } from "lucide-react";

import type { AgentToolGroup } from "../api";
import { agentToolsQuery } from "../queries";

/** Off in a list: the tool by name, or all of its plugin's by the plugin's id. */
const isOff = (list: string[], group: AgentToolGroup, name: string) => list.includes(group.plugin) || list.includes(name);

/**
 * Which tools from plugins an agent gets: those ticked. `value` is what is
 * left out (tool names, or a plugin's id for all of its); `inherited`, what
 * its library agent leaves out already, shown and not changed here.
 */
export function PluginTools({
  projectId,
  value,
  onChange,
  inherited = [],
  intro,
}: {
  projectId?: string;
  value: string[];
  onChange: (value: string[]) => void;
  inherited?: string[];
  intro: string;
}) {
  const groups = (useQuery(agentToolsQuery).data ?? []).filter((g) => !projectId || !g.projects || g.projects.includes(projectId));
  const known = new Set(groups.flatMap((g) => [g.plugin, ...g.tools.map((t) => t.name)]));
  const stale = value.filter((v) => !known.has(v));

  if (groups.length === 0 && stale.length === 0) return null;

  const total = groups.reduce((n, g) => n + g.tools.length, 0);
  const gets = groups.reduce((n, g) => n + g.tools.filter((t) => !isOff(value, g, t.name) && !isOff(inherited, g, t.name)).length, 0);

  return (
    <fieldset aria-label="Tools from plugins" className="flex shrink-0 flex-col overflow-hidden rounded-xl border border-line-strong">
      <div className="flex flex-col gap-0.5 bg-surface-2 px-3.5 py-2.5">
        <p className="flex items-baseline gap-2">
          <b className="flex-1 text-[13.5px]">Tools from plugins</b>
          <span className="text-[12px] text-subtle">
            {gets} of {total}
          </span>
        </p>
        <p className="text-[12px] text-subtle">{intro}</p>
      </div>
      {groups.map((g) => (
        <Group key={g.plugin} group={g} value={value} inherited={inherited} onChange={onChange} />
      ))}
      {stale.length > 0 && (
        <div className="flex flex-col gap-1 border-t border-line px-3.5 py-2.5 text-[12.5px]">
          {stale.map((name) => (
            <label key={name} className="flex min-h-9 items-center gap-2.5 text-muted">
              <input type="checkbox" checked={false} onChange={() => onChange(value.filter((v) => v !== name))} className="size-4 accent-[var(--color-accent)]" />
              <span className="font-mono break-all line-through">{name}</span>
              <span className="text-[12px]">not offered here now; tick to forget it</span>
            </label>
          ))}
        </div>
      )}
    </fieldset>
  );
}

function Group({ group, value, inherited, onChange }: { group: AgentToolGroup; value: string[]; inherited: string[]; onChange: (value: string[]) => void }) {
  const byAgent = (name: string) => isOff(inherited, group, name);
  const open = group.tools.filter((t) => !byAgent(t.name));
  const on = open.filter((t) => !isOff(value, group, t.name));
  const [shown, setShown] = useState(on.length > 0 && on.length < open.length);
  const allByAgent = open.length === 0;
  const names = group.tools.map((t) => t.name);
  // Without the plugin and its tools: what the rest of the list says.
  const rest = value.filter((v) => v !== group.plugin && !names.includes(v));

  const setPlugin = (checked: boolean) => onChange(checked ? rest : [...rest, group.plugin]);

  const setTool = (name: string, checked: boolean) => {
    const off = open.filter((t) => (t.name === name ? !checked : isOff(value, group, t.name))).map((t) => t.name);

    onChange(off.length === open.length ? [...rest, group.plugin] : [...rest, ...off]);
  };

  return (
    <div role="group" aria-label={group.name} className="flex flex-col border-t border-line px-3.5 py-2">
      <div className="flex min-h-9 items-center gap-2.5">
        <input
          type="checkbox"
          aria-label={`${group.name}: all its tools`}
          checked={on.length > 0}
          disabled={allByAgent}
          ref={(el) => {
            if (el) el.indeterminate = on.length > 0 && on.length < open.length;
          }}
          onChange={(e) => setPlugin(e.target.checked)}
          className="size-4 accent-[var(--color-accent)]"
        />
        <b className={allByAgent ? "text-muted line-through" : undefined}>{group.name}</b>
        <span className={on.length === 0 ? "text-[12px] text-waiting" : "text-[12px] text-subtle"}>
          {allByAgent ? "left out by the agent" : on.length === 0 ? "all left out" : `${on.length} of ${open.length}`}
        </span>
        <span className="flex-1" />
        <button type="button" aria-expanded={shown} onClick={() => setShown(!shown)} className="flex min-h-9 items-center gap-1 text-[12px] text-subtle hover:text-fg">
          {shown ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          {shown ? "Hide" : group.tools.length === 1 ? "Show 1 tool" : `Show ${group.tools.length} tools`}
        </button>
      </div>
      {shown && (
        <ul className="flex flex-col pl-6.5">
          {group.tools.map((t) => {
            const agentOff = byAgent(t.name);
            const off = agentOff || isOff(value, group, t.name);

            return (
              <li key={t.name}>
                <label className="flex items-start gap-2.5 py-1.5 text-[12.5px]">
                  <input type="checkbox" checked={!off} disabled={agentOff} onChange={(e) => setTool(t.name, e.target.checked)} className="mt-0.5 size-4 accent-[var(--color-accent)]" />
                  <span className="flex min-w-0 flex-col">
                    <span className={off ? "font-mono break-all text-muted line-through" : "font-mono break-all text-fg-2"}>{t.name}</span>
                    <span className="text-subtle">
                      {t.description}
                      {agentOff ? " · left out by the agent" : off ? " · left out" : ""}
                    </span>
                  </span>
                </label>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
