import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Users, X } from "lucide-react";

import type { ProjectView, ProjectRole } from "@/api";
import { sessionQuery } from "@/auth";
import { displayName, usersQuery } from "@/users";
import { membersQuery, useRemoveMember, useSetMember } from "./admin";
import { ask } from "@/components/Confirm";
import { Avatar, Badge } from "@/components/Avatar";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorText, Select } from "@/components/ui";
import { oneOf } from "@/parse";

const ROLES: readonly ProjectRole[] = ["owner", "member"];
const roleOf = (value: string): ProjectRole => oneOf(value, ROLES) ?? "member";

/** Who can see and work in a project. Owners and admins add, change and remove members. */
export function MembersDialog({ project, onClose }: { project: ProjectView | null; onClose: () => void }) {
  return (
    <Dialog open={!!project} onClose={onClose} title={project ? `Members of ${project.name}` : "Members"}>
      {project && <Members project={project} onLeft={onClose} />}
    </Dialog>
  );
}

/** The member list with its controls, also shown inline on the project settings page. */
export function Members({ project, onLeft }: { project: ProjectView; onLeft: () => void }) {
  const me = useQuery(sessionQuery).data?.user;
  const members = useQuery(membersQuery(project.id));
  const users = useQuery(usersQuery);
  const setMember = useSetMember(project.id);
  const remove = useRemoveMember(project.id);
  const navigate = useNavigate();
  const [adding, setAdding] = useState<{ userId: string; role: ProjectRole }>({ userId: "", role: "member" });

  const manage = members.data?.can_manage ?? false;
  const list = members.data?.members ?? [];
  const owners = list.filter((m) => m.role === "owner").length;
  const candidates = users.data?.filter((u) => !u.disabled && !list.some((m) => m.user.id === u.id)) ?? [];

  return (
    <div className="flex flex-col gap-4">
      <ErrorText error={members.error ?? setMember.error ?? remove.error} />
      <ul className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
        {list.map((m) => {
          const self = m.user.id === me?.id;
          const lastOwner = m.role === "owner" && owners <= 1;

          return (
            <li key={m.user.id} className="flex items-center gap-3 py-2 pr-2 pl-3">
              <Avatar user={m.user} />
              <div className="min-w-0 flex-1">
                <p className="flex flex-wrap items-center gap-1.5">
                  <span className="font-medium text-fg">{displayName(m.user)}</span>
                  {self && <Badge>You</Badge>}
                  {m.user.disabled && <Badge tone="warn">Disabled</Badge>}
                </p>
                <p className="truncate text-[12px] text-subtle">
                  <span className="font-mono">{m.user.username}</span>
                </p>
              </div>
              {manage ? (
                <Select
                  aria-label={`Role of ${displayName(m.user)}`}
                  value={m.role}
                  disabled={lastOwner}
                  title={lastOwner ? "A project needs at least one owner" : undefined}
                  onChange={(e) => setMember.mutate({ userId: m.user.id, role: roleOf(e.target.value) })}
                  className="!h-9 !w-auto shrink-0 max-sm:!h-11"
                >
                  <option value="owner">Owner</option>
                  <option value="member">Member</option>
                </Select>
              ) : (
                <Badge tone={m.role === "owner" ? "accent" : "plain"}>{m.role === "owner" ? "Owner" : "Member"}</Badge>
              )}
              {(manage || self) && (
                <button
                  type="button"
                  aria-label={self ? "Leave the project" : `Remove ${displayName(m.user)}`}
                  title={lastOwner ? "A project needs at least one owner" : self ? "Leave the project" : "Remove"}
                  disabled={lastOwner}
                  onClick={async () => {
                    const question = self
                      ? `Leave ${project.name}? You will no longer see it.`
                      : `Remove ${displayName(m.user)} from ${project.name}?`;

                    if (!(await ask({ title: question, confirm: self ? "Leave" : "Remove", danger: true }))) return;
                    remove.mutate(m.user.id, {
                      onSuccess: () => {
                        if (self && !me?.is_admin) {
                          onLeft();
                          void navigate({ to: "/projects" });
                        }
                      },
                    });
                  }}
                  className="flex size-9 shrink-0 items-center justify-center rounded-lg text-subtle hover:bg-surface-2 hover:text-fg disabled:opacity-40 max-sm:size-11"
                >
                  <X size={16} aria-hidden="true" />
                </button>
              )}
            </li>
          );
        })}
      </ul>

      {manage && candidates.length === 0 && (
        <p className="text-[13px] text-muted">Every user is a member already. Add users in Settings → Users first.</p>
      )}
      {manage && candidates.length > 0 && (
        <form
          onSubmit={(e) => {
            e.preventDefault();

            if (adding.userId)
              setMember.mutate(adding, { onSuccess: () => setAdding({ userId: "", role: "member" }) });
          }}
          className="flex flex-col gap-2"
        >
          <label htmlFor="add-member" className="text-subtle">
            Add a member
          </label>
          <div className="flex flex-wrap gap-2">
            <Select
              id="add-member"
              value={adding.userId}
              onChange={(e) => setAdding({ ...adding, userId: e.target.value })}
              className="min-w-0 flex-1 basis-48"
            >
              <option value="">Choose a user…</option>
              {candidates.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.display_name ? `${u.display_name} (${u.username})` : u.username}
                </option>
              ))}
            </Select>
            <Select
              aria-label="Role"
              value={adding.role}
              onChange={(e) => setAdding({ ...adding, role: roleOf(e.target.value) })}
              className="!w-auto"
            >
              <option value="member">Member</option>
              <option value="owner">Owner</option>
            </Select>
            <Button type="submit" variant="primary" disabled={!adding.userId || setMember.isPending}>
              Add
            </Button>
          </div>
        </form>
      )}
      <p className="text-[12px] text-subtle">
        Members see the project and work in it: tasks, sessions and reviews. Owners also change its workflows and settings,
        manage members and can remove the project. Admins can do everything.
      </p>
    </div>
  );
}

/** A project's members, from its card on the Projects page. */
export function MembersButton({ project }: { project: ProjectView }) {
  const [open, setOpen] = useState(false);

  return (
    <>
      <Button
        variant="ghost"
        aria-label={`Members of ${project.name}`}
        title="Members"
        onClick={() => setOpen(true)}
        className="relative z-10 !min-h-8 !px-2"
      >
        <Users size={16} aria-hidden="true" />
      </Button>
      <MembersDialog project={open ? project : null} onClose={() => setOpen(false)} />
    </>
  );
}
