import { useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";

import type { Board, Task } from "../api";
import { BulkBar } from "../components/BulkBar";
import { Dropdown } from "../components/Dropdown";
import { LabelList } from "../components/Labels";
import { Progress } from "../components/Progress";
import { WorkflowTag } from "../components/WorkflowTag";
import { timeAgo } from "../components/ui";
import { useKeptScroll } from "../keptScroll";
import { harnessAndModel } from "../models";
import { byOrder, whereOf, type Place, type Placed } from "../turn";
import { Badges, usePlaced } from "./WhoseTurn";
import { frame } from "../plugins/frame";

const groupBys = ["turn", "workflow", "column", "label", "none"] as const;

type GroupBy = (typeof groupBys)[number];

/** Kept by the plugin's frame (`stithy.keep`): how the table is grouped. */
const groupKey = "group";

const places: { place: Place; name: string; color: string }[] = [
  { place: "yours", name: "Your turn", color: "var(--color-waiting)" },
  { place: "stuck", name: "Stuck", color: "var(--color-danger)" },
  { place: "working", name: "Agents working", color: "var(--color-working)" },
  { place: "theirs", name: "Someone else's turn", color: "var(--color-muted)" },
  { place: "next", name: "Backlog", color: "var(--color-fg)" },
  { place: "done", name: "Done", color: "var(--color-subtle)" },
];

/** What is happening on the task now, in a few words, and in which color. */
interface Now {
  text: string;
  /** A text color class. */
  color: string;
}

function now(p: Placed): Now {
  if (p.place === "stuck") return { text: p.why ?? "stuck", color: "text-danger" };

  if (p.session && p.place === "working") return { text: `${harnessAndModel(p.session)}${p.session.activity ? ` · ${p.session.activity}` : ""}`, color: "text-working" };

  // Someone else's task waits for its assignee, not for you.
  const theirs = p.place === "theirs";

  if (p.turn?.kind === "question") return theirs ? { text: "asks its assignee", color: "text-muted" } : { text: "asks you", color: "text-waiting" };

  if (p.why) return { text: p.why, color: "text-muted" };

  if (p.turn?.kind === "button") return { text: p.turn.buttons.map((b) => b.label).join(" · ") || (theirs ? "their turn" : "your turn"), color: theirs ? "text-muted" : "text-waiting" };

  return { text: p.place === "done" ? "done" : "—", color: "text-subtle" };
}

/**
 * The board as one dense table: every task of the shown workflows, grouped by whose turn
 * (or workflow, column, label), searchable, with rows to select for bulk actions. One
 * workflow's pipeline is this table filtered to it and grouped by column.
 */
export function BoardTable({ projectId, board, shown }: { projectId: string; board: Board; shown: (t: Task) => boolean }) {
  const placed = usePlaced(projectId, board, shown);
  const [group, setGroup] = useState<GroupBy>(() => groupBys.find((g) => g === frame().kept(groupKey)) ?? "turn");
  const [withDone, setWithDone] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());

  // The board's filters (workflow, label, person, search) are in `shown` already.
  const rows = useMemo(() => placed.all.filter((p) => withDone || p.place !== "done"), [placed.all, withDone]);

  const groups = useMemo((): { name: string; color: string; rows: Placed[] }[] => {
    const changed = (a: Placed, b: Placed) => b.task.updated_at - a.task.updated_at;

    if (group === "turn") {
      return places.map(({ place, name, color }) => ({
        name,
        color,
        rows: rows.filter((r) => r.place === place).sort(place === "next" ? (a, b) => byOrder(a.task, b.task) : changed),
      }));
    }


    if (group === "none") return [{ name: "", color: "", rows: [...rows].sort(changed) }];

    const keyOf = (p: Placed): string[] => {
      const at = whereOf(board, p.task);

      if (group === "workflow") return [at.workflow];

      if (group === "column") return [`${at.workflow} · ${at.column.split(" · ")[0]}`];

      return p.task.labels.length ? p.task.labels : ["No label"];
    };

    const map = new Map<string, Placed[]>();

    for (const r of rows) for (const k of keyOf(r)) map.set(k, [...(map.get(k) ?? []), r]);

    // By name; a workflow's columns in the workflow's order.
    const order = (k: string): [string, number] => {
      const first = map.get(k)![0]!;

      return group === "column" ? [whereOf(board, first.task).workflow, whereOf(board, first.task).index] : [k, 0];
    };

    return [...map.keys()]
      .sort((a, b) => {
        const [x, i] = order(a);
        const [y, j] = order(b);

        return x.localeCompare(y) || i - j;
      })
      .map((k) => ({ name: k, color: "var(--color-fg-2)", rows: map.get(k)!.sort(changed) }));
  }, [rows, group, board]);

  const chosen = board.tasks.filter((t) => selected.has(t.id));
  const toggle = (id: string) => setSelected((s) => (s.has(id) ? new Set([...s].filter((x) => x !== id)) : new Set([...s, id])));
  const visible = groups.flatMap((g) => g.rows);
  const all = visible.length > 0 && visible.every((r) => selected.has(r.task.id));
  const scroll = useKeptScroll<HTMLDivElement>(`${projectId}:table`);
  const field = "min-h-9 rounded-full border border-line-strong px-3 text-[12.5px] text-muted hover:text-fg";

  return (
    <div ref={scroll} className="relative flex min-h-0 flex-1 flex-col overflow-auto px-3 pt-3 pb-6 sm:px-5">
      <div className="mx-auto flex w-full max-w-[1400px] flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <Dropdown
            aria-label="Group by"
            heading="Group by"
            value={group}
            options={[
              { value: "turn", label: "Whose turn" },
              { value: "workflow", label: "Workflow" },
              { value: "column", label: "Column" },
              { value: "label", label: "Label" },
              { value: "none", label: "No groups" },
            ]}
            onChange={(g) => {
              const next = groupBys.find((x) => x === g) ?? "turn";
              void frame().keep(groupKey, next);
              setGroup(next);
            }}
            className={field}
          >
            Group: {{ turn: "whose turn", workflow: "workflow", column: "column", label: "label", none: "none" }[group]} ▾
          </Dropdown>
          <button type="button" aria-pressed={withDone} onClick={() => setWithDone(!withDone)} className={clsx(field, withDone && "border-[#6a3a1c] bg-accent-soft text-[#ff9a5f]")}>
            {withDone ? "With done" : "Without done"}
          </button>
        </div>

        <div className="overflow-x-auto rounded-xl border border-line bg-rail">
          <table aria-label="Tasks" className="w-full min-w-[960px] border-collapse text-[13px]">
            <thead>
              <tr className="text-left text-[12px] text-subtle">
                <th className="w-8 border-b border-line-strong px-2.5 py-2 font-medium">
                  <input type="checkbox" aria-label="Select all" checked={all} onChange={() => setSelected(all ? new Set() : new Set(visible.map((r) => r.task.id)))} className="size-4 accent-accent" />
                </th>
                {["#", "Title", "Workflow", "Column", "Progress", "Now", "Labels", "Changed"].map((h) => (
                  <th key={h} className="border-b border-line-strong px-2.5 py-2 font-medium whitespace-nowrap">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            {groups
              .filter((g) => g.rows.length > 0)
              .map((g) => (
                <tbody key={g.name} aria-label={g.name || undefined}>
                  {g.name && (
                    <tr>
                      <td colSpan={9} className="border-b border-line bg-panel px-2.5 py-2 text-[12px] text-subtle">
                        <span className="text-[13px] font-semibold" style={{ color: g.color }}>
                          {g.name}
                        </span>{" "}
                        · {g.rows.length}
                      </td>
                    </tr>
                  )}
                  {g.rows.map((p) => {
                    const at = whereOf(board, p.task);
                    const n = now(p);

                    return (
                      <tr key={p.task.id} className={clsx("border-b border-line", selected.has(p.task.id) && "bg-[#221a12]")}>
                        <td className="px-2.5 py-2">
                          <input type="checkbox" aria-label={`Select #${p.task.number}`} checked={selected.has(p.task.id)} onChange={() => toggle(p.task.id)} className="size-4 accent-accent" />
                        </td>
                        <td className="px-2.5 py-2 font-mono text-subtle">{p.task.number}</td>
                        <td className="max-w-[28rem] px-2.5 py-2 font-medium">
                          <span className="flex items-center gap-1.5">
                            <Link to="/p/$projectId/tasks/$taskId" params={{ projectId, taskId: p.task.id }} className="line-clamp-2 text-fg [overflow-wrap:anywhere] hover:underline">
                              {p.task.title}
                            </Link>
                            <Badges board={board} task={p.task} />
                          </span>
                        </td>
                        <td className="px-2.5 py-2 whitespace-nowrap">
                          <WorkflowTag board={board} task={p.task} />
                        </td>
                        <td className="px-2.5 py-2 whitespace-nowrap">{at.column}</td>
                        <td className="px-2.5 py-2">
                          <Progress steps={at.steps} index={at.index} place={p.place} />
                        </td>
                        <td className={clsx("max-w-[16rem] truncate px-2.5 py-2", n.color)} title={n.text}>
                          {n.text}
                        </td>
                        <td className="px-2.5 py-2">
                          <LabelList labels={p.task.labels} />
                        </td>
                        <td className="px-2.5 py-2 whitespace-nowrap text-subtle">{timeAgo(p.task.updated_at)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              ))}
          </table>
          {visible.length === 0 && <p className="px-3 py-6 text-center text-subtle">{board.tasks.length ? "No task matches." : "No tasks yet."}</p>}
        </div>
        {!withDone && placed.done.length > 0 && (
          <button type="button" onClick={() => setWithDone(true)} className="self-start text-[12.5px] text-[#ff9a5f] hover:text-[#ffb98a]">
            Show the {placed.done.length} done
          </button>
        )}
        {chosen.length > 0 && <BulkBar board={board} selected={chosen} onDone={() => setSelected(new Set())} />}
      </div>
    </div>
  );
}

