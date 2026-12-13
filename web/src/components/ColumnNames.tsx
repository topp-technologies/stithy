import { useState } from "react";
import { AlertTriangle } from "lucide-react";

import type { Workflow } from "../api";
import { Button, Input } from "./ui";

const key = (name: string) => name.trim().toLowerCase();

/** The columns `after` has that `before` hadn't, with a new name for those
 * whose name the workflow already had ("Review" → "Review 2"). */
export function newColumns(before: Workflow, after: Workflow): { id: string; name: string; clash: boolean }[] {
  const had = new Set(before.states.map((s) => s.id));
  const names = new Set(before.states.map((s) => key(s.name)));

  return after.states.flatMap((s): { id: string; name: string; clash: boolean }[] => {
    if (had.has(s.id)) return [];

    if (!names.has(key(s.name))) {
      names.add(key(s.name));

      return [{ id: s.id, name: s.name, clash: false }];
    }

    let n = 2;

    while (names.has(key(`${s.name} ${n}`))) n += 1;
    const name = `${s.name} ${n}`;

    names.add(key(name));

    return [{ id: s.id, name, clash: true }];
  });
}

/** `wf` with its columns renamed. */
export function withNames(wf: Workflow, names: Record<string, string>): Workflow {
  return { ...wf, states: wf.states.map((s) => (names[s.id]?.trim() ? { ...s, name: names[s.id]!.trim() } : s)) };
}

/** Names for the columns a block brings, when one of them is already a
 * column of the workflow. */
export function ColumnNames({
  before,
  after,
  onDone,
  onBack,
}: {
  before: Workflow;
  after: Workflow;
  onDone: (wf: Workflow) => void;
  onBack: () => void;
}) {
  const [cols] = useState(() => newColumns(before, after));
  const [names, setNames] = useState<Record<string, string>>(() => Object.fromEntries(cols.map((c) => [c.id, c.name])));
  const others = new Set(before.states.map((s) => key(s.name)));
  const chosen = cols.map((c) => key(names[c.id] ?? ""));

  const problem = (id: string, i: number): string | null => {
    const k = key(names[id] ?? "");

    if (!k) return "Give it a name.";

    if (others.has(k)) return "The workflow has a column with this name.";

    if (chosen.indexOf(k) !== i) return "Another new column has this name.";

    return null;
  };

  const bad = cols.some((c, i) => problem(c.id, i));

  return (
    <div className="flex flex-col gap-3" role="group" aria-label="Names of the new columns">
      <p className="flex items-start gap-2 text-[13px] text-fg-2">
        <AlertTriangle size={15} className="mt-0.5 shrink-0 text-waiting" aria-hidden="true" />
        The workflow already has a column with a name this block brings. Name the new columns so you can tell them apart.
      </p>
      <ul className="flex flex-col gap-2">
        {cols.map((c, i) => {
          const p = problem(c.id, i);
          const was = after.states.find((s) => s.id === c.id)?.name ?? c.name;

          return (
            <li key={c.id} className="flex flex-col gap-1">
              <label htmlFor={`col-${c.id}`} className="text-[12.5px] font-medium text-fg-2">
                New column “{was}”{c.clash && <span className="font-normal text-waiting"> · the workflow has one already</span>}
              </label>
              <Input
                id={`col-${c.id}`}
                value={names[c.id] ?? ""}
                aria-invalid={!!p}
                onChange={(e) => setNames((n) => ({ ...n, [c.id]: e.target.value }))}
              />
              {p && <p className="text-[12px] text-danger">{p}</p>}
            </li>
          );
        })}
      </ul>
      <div className="flex justify-end gap-2">
        <Button onClick={onBack}>Back</Button>
        <Button variant="primary" disabled={bad} onClick={() => onDone(withNames(after, names))}>
          Add with these names
        </Button>
      </div>
    </div>
  );
}
