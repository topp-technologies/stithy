// Budgets per person: a project's limits per member (its settings), each
// person's across projects (the Budgets page, for admins), and the dialog
// of a person whose limit paused their agents.

import { useEffect, useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { PauseCircle, X } from "lucide-react";

import { api } from "@/api";
import { Button, ErrorText, Input, Select } from "@/components/ui";
import type { Person } from "@/gen/Person";
import type { UserView } from "@/gen/UserView";
import { bool, fields, list, num, text, type Raw } from "@/parse";
import { BudgetBar, amount, asText, day, dollars } from "./parts";
import { frame } from "@/plugins/frame";

/** What agents spend changes while a view is open. */
const FRESH = 15_000;

/** A person's limit, as the plugin shows it. */
interface Limit {
  person: string;
  name: string;
  month_usd: number | null;
  pause: boolean;
  spent_usd: number;
  paused: boolean;
  /** A member's: the project's; a person's: none. */
  project: string | null;
  /** In the dialog: a limit across projects (an admin's). */
  across: boolean;
}

function limitOf(raw: Raw): Limit {
  const o = fields(raw) ?? {};

  return {
    person: text(o.person) ?? "",
    name: text(o.name) ?? "Someone",
    month_usd: num(o.month_usd) ?? null,
    pause: bool(o.pause) ?? false,
    spent_usd: num(o.spent_usd) ?? 0,
    paused: bool(o.paused) ?? false,
    project: text(o.project) ?? null,
    across: bool(o.across) ?? false,
  };
}

const limitsOf = (raw: Raw) => (list(raw) ?? []).map(limitOf);

/** One limit's spending this month, with its bar. */
function Spent({ l, label }: { l: Limit; label: string }) {
  if (l.month_usd === null) return null;

  return (
    <div className="flex flex-col gap-1">
      <p className="flex justify-between gap-2 text-[12px] text-subtle">
        <span className={clsx(l.paused && "text-waiting")}>{l.paused ? "Paused: limit reached" : "This month"}</span>
        <span className="tabular-nums">
          {dollars(l.spent_usd)} of {dollars(l.month_usd)}
        </span>
      </p>
      <BudgetBar spent={l.spent_usd} limit={l.month_usd} label={label} />
    </div>
  );
}

interface Members {
  limits: Limit[];
  pause: boolean;
  resets_on: string;
  can_manage: boolean;
}

function membersOf(raw: Raw): Members {
  const o = fields(raw) ?? {};

  return { limits: limitsOf(o.limits), pause: bool(o.pause) ?? false, resets_on: text(o.resets_on) ?? "", can_manage: bool(o.can_manage) ?? false };
}

/** A project's limits per person, in its settings. */
export function MemberLimits({ project }: { project: string }) {
  const client = useQueryClient();
  const current = useQuery({ queryKey: ["members"], queryFn: async () => membersOf(await frame().plugin("members")), refetchInterval: FRESH });
  const people = useQuery({ queryKey: ["people", project], queryFn: () => api<Person[]>(`/projects/${project}/people`) }).data ?? [];
  const [draft, setDraft] = useState<{ limits: { person: string; amount: string }[]; pause: boolean } | null>(null);

  const save = useMutation({
    mutationFn: async (body: { limits: { person: string; name: string; month_usd: number | null }[]; pause: boolean }) => membersOf(await frame().plugin("save_members", body)),
    onSuccess: (saved) => {
      client.setQueryData(["members"], saved);
      setDraft(null);
    },
  });

  useEffect(() => {
    if (current.data && !draft) setDraft({ limits: current.data.limits.map((l) => ({ person: l.person, amount: asText(l.month_usd) })), pause: current.data.pause });
  }, [current.data, draft]);
  const v = current.data;

  if (!v || !draft) return <ErrorText error={current.error} />;
  const edit = v.can_manage;

  const nameOf = (id: string) => {
    const p = people.find((x) => x.id === id);

    return p?.display_name ?? p?.username ?? v.limits.find((l) => l.person === id)?.name ?? "Someone";
  };

  const unlimited = people.filter((p) => !draft.limits.some((l) => l.person === p.id));
  const bad = draft.limits.some((l) => amount(l.amount) === null);
  const body = { limits: draft.limits.map((l) => ({ person: l.person, name: nameOf(l.person), month_usd: amount(l.amount) })), pause: draft.pause };
  const changed = JSON.stringify(body.limits.map((l) => [l.person, l.month_usd])) !== JSON.stringify(v.limits.map((l) => [l.person, l.month_usd])) || draft.pause !== v.pause;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate(body);
  };

  return (
    <form aria-label="Budgets per person" onSubmit={submit} className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4">
      <p className="text-[12.5px] text-subtle">
        What each person's agents may spend in this project per calendar month (server time), at API prices.
        {v.resets_on && ` Starts again ${day(v.resets_on)}.`}
      </p>
      {draft.limits.length > 0 && (
        <ul aria-label="Limits per person" className="flex flex-col divide-y divide-line rounded-lg border border-line">
          {draft.limits.map((d, i) => {
            const seen = v.limits.find((l) => l.person === d.person);

            return (
              <li key={d.person} className="flex flex-col gap-1.5 px-3 py-2">
                <div className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate font-medium text-fg-2">{nameOf(d.person)}</span>
                  <label htmlFor={`limit-${d.person}`} className="sr-only">
                    {nameOf(d.person)}'s limit per month, in dollars
                  </label>
                  <span className="text-subtle" aria-hidden="true">
                    $
                  </span>
                  <Input
                    id={`limit-${d.person}`}
                    inputMode="decimal"
                    disabled={!edit}
                    value={d.amount}
                    onChange={(e) => {
                      const limits = [...draft.limits];
                      limits[i] = { ...d, amount: e.target.value };
                      setDraft({ ...draft, limits });
                    }}
                    className="!h-8 !w-24 shrink-0 max-sm:!h-11"
                  />
                  {edit && (
                    <button
                      type="button"
                      aria-label={`Remove ${nameOf(d.person)}'s limit`}
                      onClick={() => setDraft({ ...draft, limits: draft.limits.filter((x) => x.person !== d.person) })}
                      className="flex size-9 items-center justify-center rounded text-subtle hover:text-fg max-sm:size-11"
                    >
                      <X size={14} aria-hidden="true" />
                    </button>
                  )}
                </div>
                {seen && <Spent l={seen} label={`${nameOf(d.person)}'s budget used`} />}
              </li>
            );
          })}
        </ul>
      )}
      {edit && unlimited.length > 0 && (
        <Select
          aria-label="Add a limit for"
          value=""
          onChange={(e) => {
            if (e.target.value) setDraft({ ...draft, limits: [...draft.limits, { person: e.target.value, amount: "10" }] });
          }}
          className="sm:w-64"
        >
          <option value="">Add a limit for…</option>
          {unlimited.map((p) => (
            <option key={p.id} value={p.id}>
              {p.display_name ?? p.username}
            </option>
          ))}
        </Select>
      )}
      {draft.limits.length === 0 && !edit && <p className="text-[13px] text-muted">Nobody has a limit of their own in this project.</p>}
      <label className="flex items-start gap-2.5">
        <input type="checkbox" disabled={!edit} checked={draft.pause} onChange={(e) => setDraft({ ...draft, pause: e.target.checked })} className="mt-1 size-4 accent-accent" />
        <span>
          Pause their agents at the limit
          <span className="block text-[12px] text-subtle">They and the project's owners hear at 80% and at the limit either way.</span>
        </span>
      </label>
      {bad && (
        <p role="status" className="text-[12.5px] text-waiting">
          A limit is an amount above $0, like 10 or 2.50.
        </p>
      )}
      <ErrorText error={save.error} />
      {edit ? (
        <div className="flex justify-end">
          <Button type="submit" variant="primary" disabled={!changed || bad || save.isPending}>
            Save
          </Button>
        </div>
      ) : (
        <p className="text-[12px] text-subtle">Only the project's owners and admins change the limits.</p>
      )}
    </form>
  );
}

interface People {
  admin: boolean;
  people: Limit[];
  own: Limit;
  own_in_projects: Limit[];
  resets_on: string;
}

function peopleOf(raw: Raw): People {
  const o = fields(raw) ?? {};

  return {
    admin: bool(o.admin) ?? false,
    people: limitsOf(o.people),
    own: limitOf(o.own),
    own_in_projects: limitsOf(o.own_in_projects),
    resets_on: text(o.resets_on) ?? "",
  };
}

/** One person's limit across projects, as an admin changes it. */
function PersonRow({ l, name, onSave, saving }: { l: Limit; name: string; onSave: (month_usd: number | null, pause: boolean) => void; saving: boolean }) {
  const [typed, setTyped] = useState(asText(l.month_usd));
  const [pause, setPause] = useState(l.pause);
  const value = typed.trim() === "" ? null : amount(typed);
  const bad = typed.trim() !== "" && value === null;
  const changed = value !== l.month_usd || pause !== l.pause;

  return (
    <li className="flex flex-col gap-1.5 px-3 py-2">
      <form
        aria-label={`${name}'s monthly budget`}
        className="flex flex-wrap items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          onSave(value, pause);
        }}
      >
        <span className="min-w-0 flex-1 truncate font-medium text-fg-2">{name}</span>
        <label htmlFor={`person-${l.person}`} className="sr-only">
          {name}'s limit per month, in dollars
        </label>
        <span className="text-subtle" aria-hidden="true">
          $
        </span>
        <Input id={`person-${l.person}`} inputMode="decimal" placeholder="No limit" value={typed} onChange={(e) => setTyped(e.target.value)} className="!h-8 !w-24 shrink-0 max-sm:!h-11" />
        <label className="flex items-center gap-1.5 text-[12.5px] text-fg-2">
          <input type="checkbox" checked={pause} onChange={(e) => setPause(e.target.checked)} className="size-4 accent-accent" />
          Pause
        </label>
        <Button type="submit" variant="secondary" disabled={!changed || bad || saving} className="!min-h-8 max-sm:!min-h-11">
          Save
        </Button>
      </form>
      <Spent l={l} label={`${name}'s monthly budget used`} />
    </li>
  );
}

/** The Budgets page: one's own limits, and an admin's everyone's across projects. */
export function PeoplePage() {
  const client = useQueryClient();
  const current = useQuery({ queryKey: ["people"], queryFn: async () => peopleOf(await frame().plugin("people")), refetchInterval: FRESH });
  const admin = current.data?.admin ?? false;
  const users = useQuery({ queryKey: ["users"], queryFn: () => api<UserView[]>("/users"), enabled: admin }).data ?? [];
  const [adding, setAdding] = useState<string[]>([]);

  const save = useMutation({
    mutationFn: async (body: { person: string; name: string; month_usd: number | null; pause: boolean }) => peopleOf(await frame().plugin("save_person", body)),
    onSuccess: (saved, body) => {
      client.setQueryData(["people"], saved);
      setAdding((a) => a.filter((p) => p !== body.person));
    },
  });

  const v = current.data;

  if (!v) return <ErrorText error={current.error} />;

  const nameOf = (id: string) => {
    const u = users.find((x) => x.id === id);

    return u?.display_name ?? u?.username ?? v.people.find((l) => l.person === id)?.name ?? "Someone";
  };

  const shown = [...v.people, ...adding.filter((p) => !v.people.some((l) => l.person === p)).map((person) => limitOf({ person, name: nameOf(person) }))];
  const others = users.filter((u) => !u.disabled && !u.service && !shown.some((l) => l.person === u.id));

  return (
    <div className="mx-auto flex max-w-3xl flex-col gap-6 p-4">
      <section aria-label="Your budget" className="flex flex-col gap-2 rounded-xl border border-line bg-surface p-4">
        <h2 className="text-[13px] font-semibold text-fg">Your budget</h2>
        {v.own.month_usd === null ? (
          <p className="text-[13px] text-muted">
            No monthly limit across projects: your agents spent <b className="font-semibold text-fg">{dollars(v.own.spent_usd)}</b> this month.
          </p>
        ) : (
          <>
            <p className="text-[13px] text-fg-2">
              {dollars(v.own.spent_usd)} of {dollars(v.own.month_usd)}, across every project
              {v.own.pause ? "; at the limit your agents pause" : "; at the limit you hear of it"}
              {v.resets_on && `, until ${day(v.resets_on)}`}.
            </p>
            <Spent l={v.own} label="Your monthly budget used" />
          </>
        )}
        {v.own_in_projects.length > 0 && (
          <ul aria-label="Your limits in projects" className="mt-1 flex flex-col gap-2">
            {v.own_in_projects.map((l) => (
              <li key={l.project} className="flex flex-col gap-1">
                <span className="text-[12.5px] text-fg-2">In a project</span>
                <Spent l={l} label="Your budget in a project used" />
              </li>
            ))}
          </ul>
        )}
      </section>
      {admin && (
        <section aria-label="Monthly budgets" className="flex flex-col gap-3">
          <div>
            <h2 className="text-[13px] font-semibold text-fg">Monthly budgets</h2>
            <p className="text-[12.5px] text-subtle">
              What a person's agents may spend per calendar month across every project, at API prices. They and the admins hear at 80% and at the limit.
            </p>
          </div>
          {shown.length > 0 && (
            <ul aria-label="Monthly budgets" className="flex flex-col divide-y divide-line rounded-lg border border-line bg-surface">
              {shown.map((l) => (
                <PersonRow key={l.person} l={l} name={nameOf(l.person)} saving={save.isPending} onSave={(month_usd, pause) => save.mutate({ person: l.person, name: nameOf(l.person), month_usd, pause })} />
              ))}
            </ul>
          )}
          {others.length > 0 && (
            <Select
              aria-label="Add a budget for"
              value=""
              onChange={(e) => {
                const id = e.target.value;

                if (id) setAdding((a) => [...a, id]);
              }}
              className="sm:w-64"
            >
              <option value="">Add a budget for…</option>
              {others.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.display_name ?? u.username}
                </option>
              ))}
            </Select>
          )}
          <ErrorText error={save.error} />
        </section>
      )}
    </div>
  );
}

interface Held {
  held: Limit[];
  can_manage: boolean;
}

function heldOf(raw: Raw): Held {
  const o = fields(raw) ?? {};

  return { held: limitsOf(o.held), can_manage: bool(o.can_manage) ?? false };
}

/** A member's limit raised from the dialog. */
function RaiseMember({ l, onRaise, saving }: { l: Limit; onRaise: (month_usd: number) => void; saving: boolean }) {
  const [typed, setTyped] = useState(String(Math.ceil(Math.max(l.month_usd ?? 0, l.spent_usd) + 10)));
  const value = amount(typed);

  return (
    <form
      className="flex flex-wrap items-center gap-2"
      onSubmit={(e) => {
        e.preventDefault();

        if (value) onRaise(value);
      }}
    >
      <label htmlFor={`raise-${l.person}`} className="text-[12.5px] text-subtle">
        New limit, in dollars
      </label>
      <Input id={`raise-${l.person}`} inputMode="decimal" value={typed} onChange={(e) => setTyped(e.target.value)} className="!h-8 w-24 max-sm:!h-11" />
      <Button type="submit" variant="primary" disabled={!value || saving} className="!min-h-8 max-sm:!min-h-11">
        Raise to {value ? dollars(value) : ""}
      </Button>
    </form>
  );
}

/** What holds agents here, from the task a hold paused. */
export function HeldDialog() {
  const client = useQueryClient();
  const current = useQuery({ queryKey: ["held"], queryFn: async () => heldOf(await frame().plugin("held")), refetchInterval: FRESH });

  const raise = useMutation({
    mutationFn: async (body: { person: string; month_usd: number }) => heldOf(await frame().plugin("raise_member", body)),
    onSuccess: (saved) => {
      client.setQueryData(["held"], saved);
      void frame().close();
    },
  });

  const v = current.data;

  if (!v) return <ErrorText error={current.error} />;

  if (v.held.length === 0) return <p className="text-[13px] text-muted">Nobody's budget pauses agents here any more.</p>;

  return (
    <div className="flex flex-col gap-4">
      {v.held.map((l) => (
        <div key={`${l.across ? "all" : "here"}:${l.person}`} className="flex flex-col gap-2">
          <p role="alert" className="flex items-start gap-1.5 text-[12.5px] text-waiting">
            <PauseCircle size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
            {l.across ? `${l.name}'s monthly budget across projects is used up.` : `${l.name} reached their budget in this project.`}
          </p>
          <Spent l={l} label={`${l.name}'s budget used`} />
          {!l.across && v.can_manage && <RaiseMember l={l} saving={raise.isPending} onRaise={(month_usd) => raise.mutate({ person: l.person, month_usd })} />}
          {l.across && <p className="text-[12px] text-subtle">An admin raises it on the Budgets page.</p>}
          {!l.across && !v.can_manage && <p className="text-[12px] text-subtle">The project's owners raise it in its settings.</p>}
        </div>
      ))}
      <ErrorText error={raise.error} />
    </div>
  );
}
