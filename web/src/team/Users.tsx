import { useState, type FormEvent } from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { KeyRound, Pencil, Plus, ShieldCheck, ShieldOff, SquareTerminal, UserCheck, UserX } from "lucide-react";

import type { UserView } from "@/api";
import { sessionQuery } from "@/auth";
import { projectsQuery } from "@/queries";
import { ask } from "@/components/Confirm";
import { Avatar, Badge } from "@/components/Avatar";
import { BackButton } from "@/components/BackButton";
import { Dialog } from "@/components/Dialog";
import { MoreMenu, type MenuItem } from "@/components/MoreMenu";
import { Button, ErrorText, Field, Input, PageHeader } from "@/components/ui";
import { displayName, usersQuery } from "@/users";
import { membersQuery, useCreateUser, useResetPassword, useUpdateUser } from "./admin";
import { GroupsSection } from "./Groups";
import { AllRunners, ConnectMachine } from "@/components/Runners";

/** Settings > Users: admins add users, reset passwords, disable logins and grant admin. */
export function UsersPage() {
  const me = useQuery(sessionQuery).data?.user;
  const users = useQuery(usersQuery);
  const update = useUpdateUser();
  const navigate = useNavigate();
  const [adding, setAdding] = useState(false);
  const [resetting, setResetting] = useState<UserView | null>(null);
  // Said once a password is set: the dialog closes on it.
  const [notice, setNotice] = useState<string | null>(null);

  // The next action makes it old news: it would seem to be about that one.
  const quiet = (items: MenuItem[]): MenuItem[] =>
    items.map((item) => ({
      ...item,
      onSelect: () => {
        setNotice(null);

        item.onSelect();
      },
    }));

  const [renaming, setRenaming] = useState<UserView | null>(null);
  const [pairing, setPairing] = useState<UserView | null>(null);
  // Which projects each user belongs to, from every project's member list.
  const projects = useQuery(projectsQuery);
  const memberLists = useQueries({ queries: (projects.data ?? []).map((p) => membersQuery(p.id)) });

  const membersLoading = memberLists.some((q) => q.isPending);

  const projectsOf = (userId: string) =>
    (projects.data ?? [])
      .filter((_, i) => memberLists[i]?.data?.members.some((m) => m.user.id === userId))
      .map((p) => p.name);

  if (me && !me.is_admin) {
    return (
      <div className="flex min-h-full flex-col">
        <PageHeader title="Users" />
        <p className="p-6 text-subtle">Only admins can manage users.</p>
      </div>
    );
  }

  const enabledAdmins = users.data?.filter((u) => u.is_admin && !u.disabled).length ?? 0;

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="Users" leading={<BackButton up={() => void navigate({ to: "/settings" })} />}>
        <Button variant="primary" onClick={() => setAdding(true)}>
          <Plus size={15} aria-hidden="true" /> Add user
        </Button>
      </PageHeader>
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-3 p-4 sm:p-6">
        <p className="text-[12px] text-subtle">
          Admins see every project and manage users. Members see the projects they were added to. Each person's agents run on their own runner, as them (Settings →
          Account → Runners); without one, they can't run agents.
        </p>
        <ErrorText error={users.error ?? update.error} />
        {notice && (
          <p role="status" className="flex items-start gap-2 text-[12.5px] text-done">
            <span className="flex-1">{notice}</span>
            <button type="button" onClick={() => setNotice(null)} className="-m-1 p-1 text-subtle hover:text-fg" aria-label="Dismiss">
              ×
            </button>
          </p>
        )}
        <ul className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          {users.data?.map((u) => {
            const lastAdmin = u.is_admin && !u.disabled && enabledAdmins <= 1;
            const self = u.id === me?.id;

            return (
              <li key={u.id} className="flex items-center gap-3 py-2.5 pr-2 pl-4">
                <Avatar user={u} className={u.disabled ? "opacity-50" : undefined} />
                <div className="min-w-0 flex-1">
                  <p className="flex flex-wrap items-center gap-1.5">
                    <span className={u.disabled ? "text-subtle line-through" : "font-medium text-fg"}>{displayName(u)}</span>
                    {u.is_admin && <Badge tone="accent">Admin</Badge>}
                    {u.service && <Badge>Service account</Badge>}
                    {u.disabled && <Badge tone="warn">Disabled</Badge>}
                    {self && <Badge>You</Badge>}
                  </p>
                  <p className="truncate text-[12px] text-subtle">
                    {/* Without a display name, the name above is the username already. */}
                    {u.display_name && <span className="font-mono">{u.username}</span>}
                    {u.display_name && " · "}
                    {u.runs_as ? (
                      <>
                        {"runs on "}
                        <span className="text-fg-2">{u.runs_as}</span>
                      </>
                    ) : (
                      <span className="text-waiting">no runner, can't run agents</span>
                    )}
                  </p>
                </div>
                <span className="w-56 shrink-0 truncate text-[12px] text-muted max-md:hidden" title={projectsOf(u.id).join(", ")}>
                  {u.is_admin ? "all projects" : membersLoading ? "" : projectsOf(u.id).join(", ") || "no projects"}
                </span>
                <MoreMenu
                  label={`Actions for ${u.username}`}
                  items={quiet([
                    { label: "Edit display name", icon: <Pencil size={15} />, onSelect: () => setRenaming(u) },
                    ...(u.service ? [] : [{ label: "Reset password", icon: <KeyRound size={15} />, onSelect: () => setResetting(u) }]),
                    ...(u.service ? [{ label: "Connect a machine", icon: <SquareTerminal size={15} />, onSelect: () => setPairing(u) }] : []),
                    u.is_admin
                      ? {
                          label: "Remove admin",
                          icon: <ShieldOff size={15} />,
                          disabled: lastAdmin,
                          title: lastAdmin ? "The last admin cannot be removed" : undefined,
                          onSelect: () => update.mutate({ id: u.id, is_admin: false }),
                        }
                      : {
                          label: "Make admin",
                          icon: <ShieldCheck size={15} />,
                          disabled: u.disabled || u.service,
                          title: u.service ? "A service account never signs in" : undefined,
                          onSelect: () => update.mutate({ id: u.id, is_admin: true }),
                        },
                    u.disabled
                      ? { label: "Enable", icon: <UserCheck size={15} />, onSelect: () => update.mutate({ id: u.id, disabled: false }) }
                      : {
                          label: "Disable",
                          icon: <UserX size={15} />,
                          danger: true,
                          disabled: self || lastAdmin,
                          title: self ? "You cannot disable yourself" : lastAdmin ? "The last admin cannot be disabled" : undefined,
                          onSelect: async () => {
                            if (await ask({ title: `Disable ${displayName(u)}?`, text: "They are logged out and cannot log in until enabled again.", confirm: "Disable", danger: true }))
                              update.mutate({ id: u.id, disabled: true });
                          },
                        },
                  ])}
                />
              </li>
            );
          })}
        </ul>
        <AllRunners nameOf={(id) => {
          const owner = users.data?.find((u) => u.id === id);

          return owner ? displayName(owner) : "";
        }} />
        {users.data && <GroupsSection users={users.data} />}
      </div>
      <AddUserDialog open={adding} onClose={() => setAdding(false)} />
      <ResetPasswordDialog
        user={resetting}
        onClose={() => setResetting(null)}
        onDone={(u) => setNotice(`${displayName(u)}'s password is set; their open sessions are logged out.`)}
      />
      <DisplayNameDialog user={renaming} onClose={() => setRenaming(null)} />
      <Dialog open={!!pairing} onClose={() => setPairing(null)} title={`A machine for ${pairing ? displayName(pairing) : ""}`}>
        <p className="mb-3 text-[13px] text-muted">The service account's agents and commands run on it, as the machine's account that runs the command.</p>
        {pairing && <ConnectMachine userId={pairing.id} label="Make a pairing code" />}
      </Dialog>
    </div>
  );
}

const emptyUser = { username: "", display_name: "", password: "", is_admin: false, service: false };

function AddUserDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const create = useCreateUser();
  const [form, setForm] = useState(emptyUser);

  const close = () => {
    setForm(emptyUser);
    create.reset();
    onClose();
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const display_name = form.display_name || undefined;

    if (form.service) {
      create.mutate({ username: form.username, display_name, is_admin: false, service: true }, { onSuccess: close });
    } else {
      create.mutate({ username: form.username, display_name, password: form.password, is_admin: form.is_admin }, { onSuccess: close });
    }
  };

  return (
    <Dialog open={open} onClose={close} title="Add user">
      <form onSubmit={submit} className="flex flex-col gap-4">
        <ErrorText error={create.error} />
        <div role="radiogroup" aria-label="Kind" className="flex flex-wrap gap-4 text-fg-2">
          <label className="flex items-center gap-2">
            <input type="radio" name="user-kind" checked={!form.service} onChange={() => setForm({ ...form, service: false })} className="accent-[var(--color-accent)]" />
            A person
          </label>
          <label className="flex items-center gap-2">
            <input type="radio" name="user-kind" checked={form.service} onChange={() => setForm({ ...form, service: true, is_admin: false })} className="accent-[var(--color-accent)]" />
            A service account
          </label>
        </div>
        {form.service && (
          <p className="text-[12px] text-subtle">
            A service account never signs in. Automations run as it, so their agents and commands don't run as a person. Add it to the projects whose
            automations use it.
          </p>
        )}
        <Field label="Username" htmlFor="new-username" hint={form.service ? "A–z, 0–9, '.', '_' and '-'." : "Used to log in: a–z, 0–9, '.', '_' and '-'."}>
          <Input
            id="new-username"
            autoComplete="off"
            autoCapitalize="none"
            required
            value={form.username}
            onChange={(e) => setForm({ ...form, username: e.target.value })}
          />
        </Field>
        <Field label="Display name (optional)" htmlFor="new-display-name">
          <Input id="new-display-name" value={form.display_name} onChange={(e) => setForm({ ...form, display_name: e.target.value })} />
        </Field>
        {!form.service && (
          <>
            <Field label="Initial password" htmlFor="new-password" hint="At least 10 characters. They can change it under Account.">
              <Input
                id="new-password"
                type="password"
                autoComplete="new-password"
                required
                minLength={10}
                value={form.password}
                onChange={(e) => setForm({ ...form, password: e.target.value })}
              />
            </Field>
            <label className="flex items-center gap-2 text-fg-2">
              <input
                type="checkbox"
                checked={form.is_admin}
                onChange={(e) => setForm({ ...form, is_admin: e.target.checked })}
                className="size-4 accent-[var(--color-accent)]"
              />
              Admin (sees all projects, manages users)
            </label>
          </>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={create.isPending}>
            {form.service ? "Add service account" : "Add user"}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function ResetPasswordDialog({ user, onClose, onDone }: { user: UserView | null; onClose: () => void; onDone: (user: UserView) => void }) {
  const reset = useResetPassword();
  const [password, setPassword] = useState("");

  const close = () => {
    setPassword("");
    reset.reset();
    onClose();
  };

  return (
    <Dialog open={!!user} onClose={close} title={`Reset password${user ? ` for ${displayName(user)}` : ""}`}>
      <form
        onSubmit={(e) => {
          e.preventDefault();

          if (user)
            reset.mutate(
              { id: user.id, password },
              {
                onSuccess: () => {
                  onDone(user);
                  close();
                },
              },
            );
        }}
        className="flex flex-col gap-4"
      >
        <ErrorText error={reset.error} />
        <Field label="New password" htmlFor="reset-password" hint="At least 10 characters. Their open sessions are logged out.">
          <Input
            id="reset-password"
            type="password"
            autoComplete="new-password"
            required
            minLength={10}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
        <div className="flex justify-end gap-2">
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={reset.isPending}>
            Set password
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function DisplayNameDialog({ user, onClose }: { user: UserView | null; onClose: () => void }) {
  const update = useUpdateUser();
  const [name, setName] = useState<string | null>(null);
  const value = name ?? user?.display_name ?? "";

  const close = () => {
    setName(null);
    update.reset();
    onClose();
  };

  return (
    <Dialog open={!!user} onClose={close} title="Display name">
      <form
        onSubmit={(e) => {
          e.preventDefault();

          if (user) update.mutate({ id: user.id, display_name: value }, { onSuccess: close });
        }}
        className="flex flex-col gap-4"
      >
        <ErrorText error={update.error} />
        <Field label={`Shown instead of "${user?.username ?? ""}"`} htmlFor="edit-display-name" hint="Leave empty to show the username.">
          <Input id="edit-display-name" value={value} onChange={(e) => setName(e.target.value)} />
        </Field>
        <div className="flex justify-end gap-2">
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={update.isPending}>
            Save
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
