// Budgets' views, in its plugin's frame: its section of a project's
// settings (and the "Budget" dialog a paused project offers), its part of a
// task's details (and the "Allow more" dialog it and a paused task offer),
// and budgets per person (People.tsx). What they show and save is the plugin's own (its `project`, `save`, `task`,
// `allow` calls); what agents spent, Stithy's.
// Built by vite.views.config.ts with STITHY_VIEWS_OF=budgets.

import "../views.css";
import { StrictMode, useEffect, useState, type FormEvent } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider, queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { PauseCircle } from "lucide-react";

import { Button, ErrorText, Field, Input } from "../../components/ui";
import { bool, fields, num, text, type Raw } from "../../parse";
import { connect, frame } from "../frame";
import { BudgetBar, amount, asText, day, dollars } from "./parts";
import { HeldDialog, MemberLimits, PeoplePage } from "./People";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

/** What agents spend changes while a view is open. */
const FRESH = 15_000;

interface ProjectBudget {
  month_usd: number | null;
  task_usd: number | null;
  pause: boolean;
  month_spent_usd: number;
  resets_on: string;
  paused: boolean;
  can_manage: boolean;
}

interface TaskBudget {
  limit_usd: number | null;
  own_limit: boolean;
  task_usd: number | null;
  spent_usd: number;
  paused: boolean;
  can_manage: boolean;
}

const orNull = (v: Raw) => num(v) ?? null;

function projectOf(raw: Raw): ProjectBudget {
  const o = fields(raw) ?? {};

  return {
    month_usd: orNull(o.month_usd),
    task_usd: orNull(o.task_usd),
    pause: bool(o.pause) ?? false,
    month_spent_usd: num(o.month_spent_usd) ?? 0,
    resets_on: text(o.resets_on) ?? "",
    paused: bool(o.paused) ?? false,
    can_manage: bool(o.can_manage) ?? false,
  };
}

function taskOf(raw: Raw): TaskBudget {
  const o = fields(raw) ?? {};

  return {
    limit_usd: orNull(o.limit_usd),
    own_limit: bool(o.own_limit) ?? false,
    task_usd: orNull(o.task_usd),
    spent_usd: num(o.spent_usd) ?? 0,
    paused: bool(o.paused) ?? false,
    can_manage: bool(o.can_manage) ?? false,
  };
}

const projectQuery = queryOptions({
  queryKey: ["budget", "project"],
  queryFn: async () => projectOf(await frame().plugin("project")),
  refetchInterval: FRESH,
});

const taskQuery = (task: string) =>
  queryOptions({
    queryKey: ["budget", "task", task],
    queryFn: async () => taskOf(await frame().plugin("task", { task })),
    refetchInterval: FRESH,
  });


/** The project's limits: per month, per task, and whether reaching one pauses the agents. */
function ProjectLimits({ inDialog }: { inDialog: boolean }) {
  const client = useQueryClient();
  const current = useQuery(projectQuery);
  const [draft, setDraft] = useState<{ month: string; task: string; pause: boolean } | null>(null);

  const save = useMutation({
    mutationFn: async (body: { month_usd: number | null; task_usd: number | null; pause: boolean }) => projectOf(await frame().plugin("save", body)),
    onSuccess: (saved) => {
      client.setQueryData(projectQuery.queryKey, saved);
      setDraft(null);

      if (inDialog) void frame().close();
    },
  });

  useEffect(() => {
    if (current.data && !draft) setDraft({ month: asText(current.data.month_usd), task: asText(current.data.task_usd), pause: current.data.pause });
  }, [current.data, draft]);
  const v = current.data;

  if (!v || !draft) return <ErrorText error={current.error} />;
  const edit = v.can_manage;
  const settings = { month_usd: amount(draft.month), task_usd: amount(draft.task), pause: draft.pause };
  // Something typed that isn't an amount: said, rather than Save quietly staying off.
  const badLimit = [draft.month, draft.task].some((t) => t.trim() !== "" && amount(t) === null);
  const changed = settings.month_usd !== v.month_usd || settings.task_usd !== v.task_usd || settings.pause !== v.pause;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate(settings);
  };

  return (
    <form aria-label="Budget" onSubmit={submit} className={clsx("flex flex-col gap-3", !inDialog && "rounded-xl border border-line bg-surface p-4")}>
      <div className="flex flex-col gap-1.5">
        <p className="flex flex-wrap items-baseline justify-between gap-x-3 text-[12.5px]">
          <span className="text-fg-2">
            This month: <b className="font-semibold text-fg">{dollars(v.month_spent_usd)}</b>
            {v.month_usd !== null && <> of {dollars(v.month_usd)}</>}
          </span>
          {v.resets_on && <span className="text-subtle">Starts again {day(v.resets_on)}</span>}
        </p>
        {v.month_usd !== null && <BudgetBar spent={v.month_spent_usd} limit={v.month_usd} label="This month's budget used" />}
        {v.paused && (
          <p role="alert" className="flex items-start gap-1.5 text-[12.5px] text-waiting">
            <PauseCircle size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
            Paused: this month's budget is reached. No agent starts in this project until you raise it or the month turns.
          </p>
        )}
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Limit per month" htmlFor="budget-month" hint="All agents of the project, from the 1st (server time).">
          <Input id="budget-month" inputMode="decimal" placeholder="No limit" disabled={!edit} value={draft.month} onChange={(e) => setDraft({ ...draft, month: e.target.value })} />
        </Field>
        <Field label="Limit per task" htmlFor="budget-task" hint="Each task's agents, over the task's life.">
          <Input id="budget-task" inputMode="decimal" placeholder="No limit" disabled={!edit} value={draft.task} onChange={(e) => setDraft({ ...draft, task: e.target.value })} />
        </Field>
      </div>
      {badLimit && (
        <p role="status" className="text-[12.5px] text-waiting">
          A limit is an amount above $0, like 10 or 2.50; leave it empty for no limit.
        </p>
      )}
      <fieldset className="flex flex-col gap-2" disabled={!edit}>
        <legend className="mb-1 text-subtle">When a limit is reached</legend>
        <label className="flex items-start gap-2.5">
          <input type="radio" name="budget-pause" checked={!draft.pause} onChange={() => setDraft({ ...draft, pause: false })} className="mt-1 size-4 accent-accent" />
          <span>
            Tell me
            <span className="block text-[12px] text-subtle">At 80% and at the limit; agents go on.</span>
          </span>
        </label>
        <label className="flex items-start gap-2.5">
          <input type="radio" name="budget-pause" checked={draft.pause} onChange={() => setDraft({ ...draft, pause: true })} className="mt-1 size-4 accent-accent" />
          <span>
            Tell me and pause the agents
            <span className="block text-[12px] text-subtle">
              They stop, and go on by themselves once the budget allows them: a task's when you allow it more, the others' when you raise the limit or the
              month turns.
            </span>
          </span>
        </label>
      </fieldset>
      <ErrorText error={save.error} />
      <div className="flex items-center justify-end gap-3">
        <span className="text-[12px] text-subtle">
          At API prices; with a subscription, what it would have cost.
          {!edit && " Only the project's owners and admins change the budget."}
        </span>
        {edit && (
          <Button type="submit" variant="primary" disabled={!changed || badLimit || save.isPending}>
            Save
          </Button>
        )}
      </div>
    </form>
  );
}

/** A task's budget: how much is used, and (for who may) allowing it more. */
function TaskBudgetView({ taskId, inDialog }: { taskId: string; inDialog: boolean }) {
  const client = useQueryClient();
  const budget = useQuery(taskQuery(taskId));
  const [more, setMore] = useState<string | null>(null);

  const allow = useMutation({
    mutationFn: async (limit_usd: number) => taskOf(await frame().plugin("allow", { task: taskId, limit_usd })),
    onSuccess: (saved) => {
      client.setQueryData(taskQuery(taskId).queryKey, saved);
      setMore(null);

      if (inDialog) void frame().close();
    },
  });

  const b = budget.data;

  if (!b) return <ErrorText error={budget.error} />;

  if (b.limit_usd === null)
    // In the task's details: nothing until its agents spent something.
    return b.spent_usd > 0 || inDialog ? (
      <p className="text-[12.5px] text-muted">
        Its agents spent <b className="font-semibold text-fg">{dollars(b.spent_usd)}</b>, with no limit (one per task is set in the project's settings).
      </p>
    ) : null;
  const limit = b.limit_usd;
  const step = b.task_usd ?? limit;
  const extra = amount(more ?? String(step));

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-1.5 text-[12.5px]">
        <p className="flex items-baseline justify-between gap-2">
          <span className="text-subtle">{b.own_limit ? "This task's own budget" : "The project's budget per task"}</span>
          <span className="text-fg-2 tabular-nums">
            {dollars(b.spent_usd)} of {dollars(limit)}
            {b.paused && <span className="text-waiting"> · paused</span>}
          </span>
        </p>
        <BudgetBar spent={b.spent_usd} limit={limit} label="Task budget used" />
      </div>
      {b.paused && (
        <p role="alert" className="flex items-start gap-1.5 text-[12.5px] text-waiting">
          <PauseCircle size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
          Paused: the budget is reached, so its agents stopped. Allow more and they go on where they stopped.
        </p>
      )}
      {b.can_manage && !inDialog && (
        <Button
          variant={b.paused ? "primary" : "secondary"}
          className="self-start !min-h-8 pointer-coarse:!min-h-11"
          onClick={() => void frame().dialog({ plugin: "budgets", view: "allow", at: taskId, title: "Allow more" }).then(() => client.invalidateQueries({ queryKey: taskQuery(taskId).queryKey }))}
        >
          Allow more…
        </Button>
      )}
      {b.can_manage && inDialog && (
        <form
          className="flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();

            if (extra) allow.mutate(Math.max(limit, b.spent_usd) + extra);
          }}
        >
          <label htmlFor="budget-more" className="text-[12.5px] text-subtle">
            Allow more, in dollars
          </label>
          <Input id="budget-more" inputMode="decimal" value={more ?? String(step)} onChange={(e) => setMore(e.target.value)} className="!h-8 w-24 max-sm:!h-11" />
          <Button type="submit" variant={b.paused ? "primary" : "secondary"} disabled={!extra || allow.isPending} className="!min-h-8 max-sm:!min-h-11">
            Allow {extra ? dollars(extra) : ""} more
          </Button>
        </form>
      )}
      <ErrorText error={allow.error} />
    </div>
  );
}

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  const stithy = await connect(() => false);
  // A limit allowed elsewhere (the dialog a paused task offers), or agents that spent more: asked again.
  stithy.on("plugin_changed", () => void qc.invalidateQueries());
  stithy.on("usage_recorded", () => void qc.invalidateQueries());
  const inDialog = stithy.place === "dialog";
  const task = stithy.view === "allow" ? stithy.at : stithy.task;

  const shown =
    stithy.view === "limit" ? (
      <HeldDialog />
    ) : stithy.view === "people" ? (
      <PeoplePage />
    ) : stithy.view === "members" ? (
      <MemberLimits project={stithy.project ?? ""} />
    ) : task ? (
      <TaskBudgetView taskId={task} inDialog={inDialog} />
    ) : (
      <ProjectLimits inDialog={inDialog} />
    );

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        <div className={clsx("bg-bg text-[14px]", inDialog && "p-4")}>{shown}</div>
      </QueryClientProvider>
    </StrictMode>,
  );
}

void start();
