import { useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";

import { sessionQuery, useLogout } from "../auth";
import { Avatar, Badge } from "../components/Avatar";
import { BackButton } from "../components/BackButton";
import { RunnersSection } from "../components/Runners";
import { Button, ErrorText, Field, Input, PageHeader } from "../components/ui";
import { avatarsQuery, displayName, useChangePassword, useSetPicture, useUpdateAccount } from "../users";
import { useMultiUser } from "../system";
import { delegationsQuery, useDelegate } from "../queries";
import { apiScopeOrder, apiScopes } from "../views";
import type { Delegation } from "../api";

/** The logged-in user's own account: picture, display name and password. */
export function AccountPage() {
  const user = useQuery(sessionQuery).data?.user;
  const logout = useLogout();
  const navigate = useNavigate();

  if (!user) return null;

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="Account" leading={<BackButton up={() => void navigate({ to: "/settings" })} />}>
        <Button onClick={() => logout.mutate()}>Log out</Button>
      </PageHeader>
      <div className="mx-auto flex w-full max-w-xl flex-col gap-4 p-4 sm:p-6">
        <div className="flex flex-wrap items-center gap-3">
          <Avatar user={user} className="size-11 text-[14px]" />
          <div className="min-w-0 flex-1">
            <p className="flex items-center gap-1.5 font-medium">
              {displayName(user)} {user.is_admin && <Badge tone="accent">Admin</Badge>}
            </p>
            <p className="font-mono text-[12px] text-subtle">{user.username}</p>
          </div>
          <Picture userId={user.id} />
        </div>
        <ProfileForm key={user.display_name ?? ""} current={user.display_name ?? ""} />
        <RunnersSection />
        <ActingAsYou />
        <PasswordForm />
      </div>
    </div>
  );
}

/** One's picture, shown in place of the initials: chosen from a file, or removed. */
function Picture({ userId }: { userId: string }) {
  const set = useSetPicture();
  const has = useQuery(avatarsQuery).data?.[userId] !== undefined;
  const input = useRef<HTMLInputElement>(null);

  return (
    <div className="flex flex-col items-end gap-1">
      <div className="flex gap-2">
        <input
          ref={input}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          aria-label="Picture"
          className="hidden"
          onChange={(e) => {
            const file = e.target.files?.[0];

            if (file) set.mutate(file);
            e.target.value = "";
          }}
        />
        <Button onClick={() => input.current?.click()} disabled={set.isPending}>
          {has ? "Change picture" : "Add a picture"}
        </Button>
        {has && (
          <Button variant="ghost" onClick={() => set.mutate(null)} disabled={set.isPending}>
            Remove
          </Button>
        )}
      </div>
      <ErrorText error={set.error} />
    </div>
  );
}

function ProfileForm({ current }: { current: string }) {
  const update = useUpdateAccount();
  const several = useMultiUser();
  const [name, setName] = useState(current);

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        update.mutate({ display_name: name });
      }}
      className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-4"
    >
      <h2 className="text-[11px] tracking-wide text-subtle">PROFILE</h2>
      <ErrorText error={update.error} />
      <Field label="Display name" htmlFor="display-name" hint={several ? "Shown on tasks, activity and members lists. Leave empty to show your username." : "Shown in the menu at the top. Leave empty to show your username."}>
        <Input id="display-name" value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      <div className="flex items-center justify-end gap-3">
        {update.isSuccess && name === current && <span className="text-[12px] text-done">Saved</span>}
        <Button type="submit" variant="primary" disabled={update.isPending || name === current}>
          Save
        </Button>
      </div>
    </form>
  );
}

function PasswordForm() {
  const change = useChangePassword();
  const [form, setForm] = useState({ current: "", next: "", repeat: "" });
  const mismatch = form.repeat !== "" && form.next !== form.repeat;

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();

        if (mismatch) return;
        change.mutate(
          { current_password: form.current, new_password: form.next },
          { onSuccess: () => setForm({ current: "", next: "", repeat: "" }) },
        );
      }}
      className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-4"
    >
      <h2 className="text-[11px] tracking-wide text-subtle">PASSWORD</h2>
      <ErrorText error={change.error} />
      {change.isSuccess && (
        <p role="status" className="rounded-lg bg-[#12251c] px-3 py-2 text-done">
          Password changed. Your other sessions were logged out.
        </p>
      )}
      <Field label="Current password" htmlFor="current-password">
        <Input
          id="current-password"
          type="password"
          autoComplete="current-password"
          required
          value={form.current}
          onChange={(e) => setForm({ ...form, current: e.target.value })}
        />
      </Field>
      <Field label="New password" htmlFor="new-password" hint="At least 10 characters.">
        <Input
          id="new-password"
          type="password"
          autoComplete="new-password"
          required
          minLength={10}
          value={form.next}
          onChange={(e) => setForm({ ...form, next: e.target.value })}
        />
      </Field>
      <Field label="Repeat new password" htmlFor="repeat-password">
        <Input
          id="repeat-password"
          type="password"
          autoComplete="new-password"
          required
          value={form.repeat}
          onChange={(e) => setForm({ ...form, repeat: e.target.value })}
          aria-invalid={mismatch}
        />
      </Field>
      {mismatch && <p className="text-[12px] text-danger">The passwords don't match.</p>}
      <div className="flex justify-end">
        <Button type="submit" variant="primary" disabled={change.isPending || mismatch}>
          Change password
        </Button>
      </div>
    </form>
  );
}

/** Plugins that ask to act as one (an automation that moves tasks in one's name): what each may do, ticked by the person. */
function ActingAsYou() {
  const delegations = useQuery(delegationsQuery).data ?? [];

  if (delegations.length === 0) return null;

  return (
    <section className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-4" data-testid="acting-as-you">
      <h2 className="text-[11px] tracking-wide text-subtle">PLUGINS ACTING AS YOU</h2>
      <p className="text-[13px] text-muted">These plugins work when nobody is looking, such as on a schedule. They do only what you tick here, as you, and never more than you could yourself.</p>
      {delegations.map((d) => (
        <DelegationRow key={d.plugin} delegation={d} />
      ))}
    </section>
  );
}

function DelegationRow({ delegation }: { delegation: Delegation }) {
  const delegate = useDelegate();
  const scopes = apiScopeOrder.filter((s) => delegation.may_ask.includes(s));
  // Ticked at once; back to what was saved if saving fails.
  const [ticked, setTicked] = useState(delegation.scopes);

  const set = (scope: (typeof scopes)[number], on: boolean) => {
    const next = on ? [...ticked, scope] : ticked.filter((s) => s !== scope);

    setTicked(next);
    delegate.mutate({ id: delegation.plugin, scopes: next }, { onError: () => setTicked(delegation.scopes) });
  };

  return (
    <div role="group" aria-label={delegation.name} className="flex flex-col gap-1.5">
      <p className="font-medium">{delegation.name}</p>
      <div className="flex flex-wrap gap-x-4 gap-y-1.5">
        {scopes.map((scope) => (
          <label key={scope} className="flex items-center gap-2 text-[13px]">
            <input type="checkbox" checked={ticked.includes(scope)} onChange={(e) => set(scope, e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
            {apiScopes[scope].title}
          </label>
        ))}
      </div>
      <ErrorText error={delegate.error} />
    </div>
  );
}
