import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Pencil, Plus, Trash2, Users } from "lucide-react";
import { api, type UserView } from "@/api";
import { ask } from "@/components/Confirm";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorText, Field, Input } from "@/components/ui";
import { displayName } from "@/users";
import type { UserGroupSave } from "@/gen/UserGroupSave";
import type { UserGroupView } from "@/gen/UserGroupView";
import { groupsQuery } from "./LibraryScope";

/** Settings > Users: groups of users, for what's shared with some people only. */
export function GroupsSection({ users }: { users: UserView[] }) {
  const groups = useQuery(groupsQuery);
  const qc = useQueryClient();
  const [editing, setEditing] = useState<UserGroupView | "new" | null>(null);

  const remove = useMutation({
    mutationFn: (id: string) => api<null>(`/groups/${id}`, { method: "DELETE" }),
    onSuccess: () => qc.invalidateQueries(),
  });

  const name = (id: string) => {
    const u = users.find((x) => x.id === id);

    return u ? displayName(u) : "a former user";
  };

  return (
    <section aria-label="Groups" className="flex flex-col gap-2">
      <div className="flex items-center gap-2 pt-4">
        <h2 className="flex-1 text-[12px] font-semibold tracking-[0.08em] text-subtle uppercase">Groups</h2>
        <Button onClick={() => setEditing("new")} className="!min-h-8 max-sm:!min-h-10">
          <Plus size={14} aria-hidden="true" /> Add group
        </Button>
      </div>
      <p className="text-[12px] text-subtle">
        People put together, such as a team. The team library can share an entry with a group only.
      </p>
      <ErrorText error={groups.error ?? remove.error} />
      {groups.isSuccess && !groups.data.length && (
        <p className="rounded-xl border border-dashed border-line px-4 py-3 text-[13px] text-muted">No groups yet.</p>
      )}
      {!!groups.data?.length && (
        <ul className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          {groups.data.map((g) => (
            <li key={g.id} className="flex items-center gap-3 py-2.5 pr-2 pl-4">
              <Users size={16} className="shrink-0 text-subtle" aria-hidden="true" />
              <div className="min-w-0 flex-1">
                <p className="font-medium text-fg">{g.name}</p>
                <p className="truncate text-[12px] text-subtle">{g.members.length ? g.members.map(name).join(", ") : "no members"}</p>
              </div>
              <Button variant="ghost" aria-label={`Edit ${g.name}`} onClick={() => setEditing(g)} className="!min-h-8 max-sm:!min-h-10">
                <Pencil size={14} aria-hidden="true" />
              </Button>
              <Button
                variant="ghost"
                aria-label={`Remove ${g.name}`}
                disabled={remove.isPending}
                onClick={async () => {
                  if (await ask({ title: `Remove the group “${g.name}”?`, text: "What the team library shares with it only is removed too.", confirm: "Remove", danger: true })) remove.mutate(g.id);
                }}
                className="!min-h-8 max-sm:!min-h-10"
              >
                <Trash2 size={14} aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
      {editing && <GroupDialog group={editing === "new" ? null : editing} users={users} onClose={() => setEditing(null)} />}
    </section>
  );
}

function GroupDialog({ group, users, onClose }: { group: UserGroupView | null; users: UserView[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(group?.name ?? "");
  const [members, setMembers] = useState<string[]>(group?.members ?? []);

  const save = useMutation({
    mutationFn: (body: UserGroupSave) =>
      group ? api<UserGroupView>(`/groups/${group.id}`, { method: "PUT", body }) : api<UserGroupView>("/groups", { method: "POST", body }),
    onSuccess: () => {
      void qc.invalidateQueries();
      onClose();
    },
  });

  const people = users.filter((u) => !u.service);

  return (
    <Dialog open onClose={onClose} title={group ? `Edit ${group.name}` : "Add a group"}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate({ name, members });
        }}
      >
        <Field label="Name" htmlFor="group-name">
          <Input id="group-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="Backend" />
        </Field>
        <fieldset className="flex flex-col gap-1.5">
          <legend className="mb-1 text-[12.5px] font-medium text-fg-2">Members</legend>
          <ul className="flex max-h-64 flex-col gap-1 overflow-auto">
            {people.map((u) => (
              <li key={u.id}>
                <label className="flex items-center gap-2.5 rounded-md px-1.5 py-1 text-[13px] text-fg-2 hover:bg-surface-2">
                  <input
                    type="checkbox"
                    checked={members.includes(u.id)}
                    onChange={(e) => setMembers((m) => (e.target.checked ? [...m, u.id] : m.filter((x) => x !== u.id)))}
                    className="size-4 accent-[var(--color-accent)]"
                  />
                  {displayName(u)} <span className="font-mono text-[12px] text-subtle">{u.username}</span>
                </label>
              </li>
            ))}
          </ul>
        </fieldset>
        <ErrorText error={save.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!name.trim() || save.isPending}>
            {group ? "Save group" : "Add group"}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
