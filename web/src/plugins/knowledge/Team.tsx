// Knowledge for a team: an entry's audience and shares (a dialog) and the
// project's reviewers and record of what agents read (its settings).

import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { api } from "@/api";
import { ask } from "@/components/Confirm";
import { Button, ErrorText, Select, ago } from "@/components/ui";
import { modelName } from "@/models";
import { frame } from "@/plugins/frame";

/** One of the plugin's calls. */
const call = <T,>(name: string, args: Record<string, string | number | string[] | null> = {}) => api<T>(`/team/${name}`, { method: "POST", body: args });

interface Named {
  id: string;
  name: string;
}

interface People {
  users: string[];
  groups: string[];
}

interface Entry {
  id: string;
  number: number;
  title: string;
  state: string;
  author: string;
}

interface Sharing {
  entry: Entry;
  audience: People;
  shares: { project_id: string; project: string; number: number }[];
  follows: string | null;
  may_limit: boolean;
  people: Named[];
  groups: Named[];
  projects: Named[];
}

interface Settings {
  reviewers: People;
  people: Named[];
  groups: Named[];
  can_manage: boolean;
}

interface Read {
  id: string;
  entry: string;
  number: number;
  task: string | null;
  person: string | null;
  model: string | null;
  how: string;
  at: number;
}

function useRefresh() {
  const client = useQueryClient();

  return () => void client.invalidateQueries({ queryKey: ["team"] });
}

/** The project's members and the server's groups, as checkboxes. */
function PeoplePicker({ label, people, groups, value, onChange, disabled }: { label: string; people: Named[]; groups: Named[]; value: People; onChange: (p: People) => void; disabled?: boolean }) {
  const toggle = (list: string[], id: string, on: boolean) => (on ? [...list, id] : list.filter((x) => x !== id));

  return (
    <fieldset aria-label={label} disabled={disabled} className="flex flex-col gap-2 disabled:opacity-60">
      {groups.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <p className="text-[12px] text-subtle">Groups (their members in this project)</p>
          {groups.map((g) => (
            <label key={g.id} className="flex min-h-9 items-center gap-2 text-[13px]">
              <input type="checkbox" className="size-4 accent-accent" checked={value.groups.includes(g.id)} onChange={(e) => onChange({ ...value, groups: toggle(value.groups, g.id, e.target.checked) })} />
              {g.name}
            </label>
          ))}
        </div>
      )}
      <div className="flex flex-col gap-1.5">
        <p className="text-[12px] text-subtle">Members</p>
        {people.map((p) => (
          <label key={p.id} className="flex min-h-9 items-center gap-2 text-[13px]">
            <input type="checkbox" className="size-4 accent-accent" checked={value.users.includes(p.id)} onChange={(e) => onChange({ ...value, users: toggle(value.users, p.id, e.target.checked) })} />
            {p.name}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

/** An entry's dialog: who sees it, and the projects it is shared with (`toShare`: starting there). */
export function EntrySharing({ entryId, toShare }: { entryId: string; toShare: boolean }) {
  const client = useQueryClient();
  // What a change answers is the entry as it is now: shown at once.
  const shownNow = (d: Sharing) => client.setQueryData(["team", "entry", entryId], d);
  const shown = useQuery({ queryKey: ["team", "entry", entryId], queryFn: () => call<Sharing>("entry", { id: entryId }) });
  const [draft, setDraft] = useState<People | null>(null);
  const [target, setTarget] = useState("");
  const data = shown.data;
  const audience = draft ?? data?.audience;

  const save = useMutation({
    mutationFn: (people: People) => call<Sharing>("set_audience", { id: entryId, users: people.users, groups: people.groups }),
    onSuccess: (d) => {
      shownNow(d);
      setDraft(null);
    },
  });

  const share = useMutation({
    mutationFn: (project: string) => call<Sharing>("share", { id: entryId, project }),
    onSuccess: (d) => {
      shownNow(d);
      setTarget("");
    },
  });

  const unshare = useMutation({ mutationFn: (project: string) => call<Sharing>("unshare", { id: entryId, project }), onSuccess: shownNow });
  const loaded = !!shown.data;

  // Opened to share it: there at once.
  useEffect(() => {
    if (toShare && loaded) document.querySelector<HTMLElement>("#shares")?.scrollIntoView({ block: "start" });
  }, [toShare, loaded]);

  if (!data || !audience) return <ErrorText error={shown.error} />;

  const k = `K${data.entry.number}`;
  const open = data.projects.filter((p) => !data.shares.some((s) => s.project_id === p.id));

  const stop = async (s: Sharing["shares"][number]) => {
    const text = `K${s.number} stays in ${s.project} as its own entry: it no longer changes with ${k}, and can be edited there.`;

    if (await ask({ title: `Stop sharing with ${s.project}?`, text, confirm: "Stop sharing" })) unshare.mutate(s.project_id);
  };

  return (
    <div className="flex flex-col gap-6 p-4 sm:p-5">
      <p className="min-w-0 text-[13.5px] text-fg-2">
        <span className="font-mono text-[12px] text-subtle">{k}</span> {data.entry.title}
      </p>

      <section aria-labelledby="who" className="flex flex-col gap-3">
        <h2 id="who" className="text-[12px] font-bold tracking-wider text-subtle">
          WHO SEES {k}
        </h2>
        {data.follows ? (
          <p className="text-[13px] text-fg-2">It is a copy of {data.follows}: who sees it follows that entry.</p>
        ) : (
          <p className="text-[12.5px] text-subtle">Nobody chosen: every member of the project and their agents. Chosen: only those people, the members of those groups, and their agents; you stay among them. Copies shared with other projects are for the same people.</p>
        )}
        <ErrorText error={save.error} />
        <PeoplePicker label="Who sees it" people={data.people} groups={data.groups} value={audience} onChange={setDraft} disabled={!data.may_limit} />
        {data.may_limit && (
          <div className="flex items-center gap-3">
            <Button variant="primary" disabled={!draft || save.isPending} onClick={() => draft && save.mutate(draft)}>
              Save
            </Button>
            {save.isSuccess && !draft && (
              <span role="status" className="text-[12.5px] text-fg-2">
                Saved.
              </span>
            )}
          </div>
        )}
      </section>

      {!data.follows && (
        <section aria-labelledby="shares" className="flex flex-col gap-3">
          <h2 id="shares" className="text-[12px] font-bold tracking-wider text-subtle">
            SHARED WITH
          </h2>
          <p className="text-[12.5px] text-subtle">Another project gets an accepted copy that changes with this entry, and ends when it ends, until you stop sharing it.</p>
          <ErrorText error={share.error ?? unshare.error} />
          {data.shares.length > 0 && (
            <ul aria-label="Shared with" className="flex flex-col gap-1">
              {data.shares.map((s) => (
                <li key={s.project_id} className="flex min-h-9 items-center gap-2 text-[13px]">
                  <span className="min-w-0 flex-1 truncate">
                    {s.project} <span className="font-mono text-[12px] text-subtle">K{s.number}</span>
                  </span>
                  <Button variant="ghost" disabled={unshare.isPending} onClick={() => void stop(s)}>
                    Stop sharing
                  </Button>
                </li>
              ))}
            </ul>
          )}
          {data.entry.state !== "accepted" ? (
            <p className="text-[13px] text-fg-2">Only an accepted entry is shared.</p>
          ) : open.length === 0 ? (
            <p className="text-[13px] text-fg-2">There is no other project of yours to share it with.</p>
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <Select aria-label="Project to share with" value={target} onChange={(e) => setTarget(e.target.value)} className="min-w-48">
                <option value="">Choose a project…</option>
                {open.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </Select>
              <Button variant="primary" disabled={!target || share.isPending} onClick={() => share.mutate(target)}>
                Share
              </Button>
            </div>
          )}
        </section>
      )}
      <div className="flex justify-end">
        <Button onClick={() => void frame().close()}>Done</Button>
      </div>
    </div>
  );
}

const how = (h: string) => (h === "list" ? "in its start list" : h === "search" ? "found by a search" : "read in full");

/** Who reviews the project's proposals, and who read its knowledge. */
export function TeamSettings() {
  const refresh = useRefresh();
  const shown = useQuery({ queryKey: ["team", "settings"], queryFn: () => call<Settings>("settings") });
  const reads = useQuery({ queryKey: ["team", "reads"], queryFn: () => call<Read[]>("reads"), enabled: !!shown.data?.can_manage });
  // Reviewers need more than one person.
  const several = useQuery({ queryKey: ["system"], queryFn: () => api<{ multi_user: boolean }>("/system") }).data?.multi_user ?? false;
  const [draft, setDraft] = useState<People | null>(null);
  const data = shown.data;
  const reviewers = draft ?? data?.reviewers;

  const save = useMutation({
    mutationFn: (p: People) => call<Settings>("set_reviewers", { users: p.users, groups: p.groups }),
    onSuccess: () => {
      setDraft(null);
      refresh();
    },
  });

  if (!data || !reviewers) return <ErrorText error={shown.error} />;

  const person = (id: string | null) => data.people.find((p) => p.id === id)?.name ?? "someone";

  return (
    <div className="flex flex-col gap-6">
      {several && (
      <section aria-labelledby="reviewers" className="flex flex-col gap-3">
        <h3 id="reviewers" className="text-[13px] font-semibold">
          Reviewers
        </h3>
        <p className="text-[12.5px] text-subtle">Who accepts and rejects the agents' proposals. Nobody chosen: every member of the project.</p>
        <ErrorText error={save.error} />
        <PeoplePicker label="Reviewers" people={data.people} groups={data.groups} value={reviewers} onChange={setDraft} disabled={!data.can_manage} />
        {data.can_manage && (
          <div className="flex items-center gap-3">
            <Button variant="primary" disabled={!draft || save.isPending} onClick={() => draft && save.mutate(draft)}>
              Save
            </Button>
            {save.isSuccess && !draft && (
              <span role="status" className="text-[12.5px] text-fg-2">
                Saved.
              </span>
            )}
          </div>
        )}
      </section>
      )}
      {data.can_manage && (
        <section aria-labelledby="reads" className="flex flex-col gap-2">
          <h3 id="reads" className="text-[13px] font-semibold">
            What agents read
          </h3>
          <p className="text-[12.5px] text-subtle">Every entry handed to an agent: for whom, with which model, and how.</p>
          <ErrorText error={reads.error} />
          {reads.data?.length === 0 && <p className="text-[13px] text-fg-2">No agent read the project's knowledge yet.</p>}
          {reads.data && reads.data.length > 0 && (
            <ul aria-label="Knowledge reads" className="flex flex-col gap-1">
              {reads.data.map((r) => (
                <li key={r.id} className="flex flex-wrap items-baseline gap-x-2 text-[13px]">
                  <span className="font-mono text-[12px]">K{r.number}</span>
                  <span>{how(r.how)}</span>
                  <span className="text-fg-2">
                    for {person(r.person)}
                    {r.model && `, ${modelName(r.model)}`}
                  </span>
                  <span className="text-[12px] text-subtle">{ago(r.at)}</span>
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  );
}
