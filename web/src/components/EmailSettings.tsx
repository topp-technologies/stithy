import { useEffect, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Mail, Send } from "lucide-react";

import type { ChannelPrefs, ChannelView, NeedKinds, NotificationPrefs } from "../api";
import { jsonObject, parseJson } from "../parse";
import { fieldsOfSchema } from "../plugins";
import { SchemaForm } from "./flow/SchemaForm";
import type { ProjectNotify } from "../gen/ProjectNotify";
import { useMultiUser } from "../system";
import { sessionQuery } from "../auth";
import { notificationsQuery, projectsQuery, useSaveNotifications, useTestChannel, useTestEmail } from "../queries";
import { Button, ErrorText, Field, Input, Select, ago } from "./ui";

const PROJECT_CHOICES: { value: ProjectNotify; label: string }[] = [
  { value: "everything", label: "Everything" },
  { value: "mine", label: "Only mine" },
  { value: "nothing", label: "Nothing" },
];

const isChoice = (v: string): v is ProjectNotify => PROJECT_CHOICES.some((c) => c.value === v);

const KINDS: { key: keyof NeedKinds; label: string; hint: string; push_only?: boolean; admin?: boolean }[] = [
  { key: "agent_asks", label: "An agent asks", hint: "A permission prompt, or a question about the task." },
  { key: "persons_step", label: "A task reaches your step", hint: "Your review, a plan to approve, comments to triage, review rounds used up." },
  { key: "proposal", label: "The assistant proposes a workflow change", hint: "It waits for you to apply or discard it." },
  { key: "agent_quiet", label: "An agent seems stuck", hint: "No sign of progress for a while.", push_only: true },
  { key: "task_ready", label: "A task's agent finished its turn", hint: "The next step is yours.", push_only: true },
  { key: "plugin_asks", label: "A plugin asks you", hint: "An automation's run failed or waits for your approval, a budget is nearly used up or reached, or another plugin needs you." },
  { key: "plugin", label: "A plugin was stopped", hint: "It failed 3 times in 10 minutes; its steps fail until you turn it on again.", admin: true },
  { key: "connection", label: "A connection keeps failing", hint: "A project's syncs with its tracker have failed for an hour; its issues don't update.", admin: true },
];

function Check({ checked, onChange, label, hint }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: string }) {
  return (
    <label className="flex items-start gap-2.5 text-fg-2">
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]"
      />
      <span>
        {label}
        {hint && <span className="block text-[12px] text-subtle">{hint}</span>}
      </span>
    </label>
  );
}

/** A channel nobody set up yet: off, and about everything. */
const NEW_CHANNEL: ChannelPrefs = {
  on: false,
  kinds: { agent_asks: true, persons_step: true, proposal: true, agent_quiet: true, task_ready: true, plugin_asks: true, plugin: true, connection: true },
  settings: {},
};

/** A notification channel plugin: on or off, where it sends, what it tells about, a test. */
function ChannelSection({
  channel,
  prefs,
  kinds,
  saved,
  onChange,
}: {
  channel: ChannelView;
  prefs: ChannelPrefs | undefined;
  kinds: typeof KINDS;
  /** What's shown is saved: a test sends with it. */
  saved: boolean;
  onChange: (prefs: ChannelPrefs) => void;
}) {
  const test = useTestChannel();
  const c = prefs ?? NEW_CHANNEL;
  const settings = jsonObject(parseJson(JSON.stringify(c.settings))) ?? {};
  const last = channel.last;

  return (
    <section aria-label={channel.name} className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3">
      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
        <Send size={17} className={c.on ? "shrink-0 text-accent" : "shrink-0 text-subtle"} aria-hidden="true" />
        <p className="font-medium">{channel.name}</p>
        <span className="text-[12px] text-subtle">a plugin</span>
      </div>
      <Check checked={c.on} onChange={(on) => onChange({ ...c, on })} label={`Send to ${channel.name} too`} hint="What it gets: a notice's title, text and link, as push shows them." />
      {c.on && (
        <>
          <SchemaForm fields={fieldsOfSchema(channel.schema)} settings={settings} onChange={(s) => onChange({ ...c, settings: s })} templates={false} idPrefix={`channel-${channel.id}`} />
          <fieldset className="flex flex-col gap-2">
            <legend className="pb-1 text-[12px] text-subtle">It tells me about</legend>
            {kinds.map((k) => (
              <Check key={k.key} checked={c.kinds[k.key]} onChange={(on) => onChange({ ...c, kinds: { ...c.kinds, [k.key]: on } })} label={k.label} />
            ))}
          </fieldset>
          {last && (
            <p role={last.error ? "alert" : "status"} className={last.error ? "text-[12px] text-[#f2a7a7]" : "text-[12px] text-muted"}>
              {last.error ? `Not sent ${ago(last.at)}: ${last.error}` : `Last sent ${ago(last.at)}`}
            </p>
          )}
          {saved && (
            <Button onClick={() => test.mutate(channel.id)} disabled={test.isPending} className="self-start">
              <Send size={14} aria-hidden="true" /> Send a test
            </Button>
          )}
        </>
      )}
    </section>
  );
}

/** Settings: what push and email tell you about, and the emails. */
export function EmailSettings() {
  const view = useQuery(notificationsQuery);
  const projects = useQuery(projectsQuery).data ?? [];
  const save = useSaveNotifications();
  const test = useTestEmail();
  const several = useMultiUser();
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const [prefs, setPrefs] = useState<NotificationPrefs | null>(null);
  const [email, setEmail] = useState("");
  const v = view.data;
  useEffect(() => {
    if (!v) return;
    setPrefs(v.prefs);
    setEmail(v.email ?? "");
  }, [v]);

  if (!v || !prefs) return <ErrorText error={view.error} />;

  const set = (patch: Partial<NotificationPrefs>) => setPrefs((p) => (p ? { ...p, ...patch } : p));
  const setKind = (key: keyof NeedKinds, on: boolean) => set({ kinds: { ...prefs.kinds, [key]: on } });

  const setProject = (id: string, choice: ProjectNotify) => {
    const next = { ...prefs.projects };

    if (choice === "everything") delete next[id];
    else next[id] = choice;
    set({ projects: next });
  };

  const dirty = JSON.stringify(prefs) !== JSON.stringify(v.prefs) || email.trim() !== (v.email ?? "");
  const shownKinds = KINDS.flatMap((k) => (k.admin && !admin ? [] : [k]));

  const submit = (e: FormEvent) => {
    e.preventDefault();
    test.reset();
    save.mutate({ prefs, email: email.trim() || null });
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2.5 rounded-xl border border-line bg-surface px-4 py-3">
        <legend className="px-1 text-[12px] text-subtle">Notify me about</legend>
        {shownKinds.map((k) => (
          <Check
            key={k.key}
            checked={prefs.kinds[k.key]}
            onChange={(on) => setKind(k.key, on)}
            label={k.push_only ? `${k.label} (no email)` : k.label}
            hint={k.hint}
          />
        ))}
      </fieldset>

      {/* With one project and one person, the choices above say it all; with others, "Only mine" doesn't. */}
      {(projects.length > 1 || (several && projects.length > 0)) && (
        <fieldset className="flex flex-col gap-2.5 rounded-xl border border-line bg-surface px-4 py-3">
          <legend className="px-1 text-[12px] text-subtle">Per project</legend>
          <p className="text-[12px] text-subtle">
            Everything: what you chose above.{" "}
            {several && "Only mine: tasks assigned to you, agents you started, and what's addressed to you, such as your automations. "}
            Nothing: no push or email from the project.
          </p>
          <ul className="flex flex-col divide-y divide-line">
            {projects.map((p) => (
              <li key={p.id} className="flex items-center gap-3 py-2">
                <span className="min-w-0 flex-1 truncate text-fg-2">{p.name}</span>
                <Select
                  aria-label={`Notifications from ${p.name}`}
                  value={prefs.projects[p.id] ?? "everything"}
                  onChange={(e) => isChoice(e.target.value) && setProject(p.id, e.target.value)}
                  className="!w-36 shrink-0"
                >
                  {/* "Only mine" tells one person nothing from "Everything": offered where several sign in (or where it's set). */}
                  {PROJECT_CHOICES.flatMap((c) =>
                    c.value !== "mine" || several || prefs.projects[p.id] === "mine"
                      ? [
                          <option key={c.value} value={c.value}>
                            {c.label}
                          </option>,
                        ]
                      : [],
                  )}
                </Select>
              </li>
            ))}
          </ul>
        </fieldset>
      )}

      <section aria-label="Email" className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3">
        <div className="flex items-center gap-2.5">
          <Mail size={17} className={prefs.email ? "shrink-0 text-accent" : "shrink-0 text-subtle"} aria-hidden="true" />
          <p className="font-medium">Email</p>
        </div>
        {!v.email_configured ? (
          <p className="text-[12px] text-muted">
            This server doesn't send emails yet: an admin adds an <code className="font-mono">[email]</code> section to its config (SMTP or
            sendmail).
          </p>
        ) : (
          <>
            <p className="text-[12px] text-subtle">
              What still waits for you after a while, in one email. Dealt with by then, it isn't sent.
            </p>
            <Field label="Address" htmlFor="notify-email">
              <Input
                id="notify-email"
                type="email"
                autoComplete="email"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                placeholder="you@example.com"
              />
            </Field>
            <Check checked={prefs.email} onChange={(on) => set({ email: on })} label="Email me what waits for me" />
            {prefs.email && (
              <>
                <Field label="After (minutes)" htmlFor="notify-delay" hint="How long something waits before it's emailed.">
                  <Input
                    id="notify-delay"
                    type="number"
                    min={0}
                    max={1440}
                    value={prefs.delay_min}
                    onChange={(e) => set({ delay_min: Math.min(1440, Math.max(0, Number(e.target.value) || 0)) })}
                    className="w-28"
                  />
                </Field>
                <Check
                  checked={prefs.skip_when_present}
                  onChange={(on) => set({ skip_when_present: on })}
                  label="Not while Stithy is open in front of me"
                  hint="The email waits while one of your Stithy pages is visible."
                />
              </>
            )}
            {!v.links_work && (
              <p className="text-[12px] text-muted">
                The links in emails need the server's <code className="font-mono">public_url</code>; without it they're paths only.
              </p>
            )}
          </>
        )}
      </section>

      {v.channels.map((c) => (
        <ChannelSection
          key={c.id}
          channel={c}
          prefs={prefs.channels[c.id]}
          kinds={shownKinds}
          saved={!dirty && !!v.prefs.channels[c.id]?.on}
          onChange={(p) => set({ channels: { ...prefs.channels, [c.id]: p } })}
        />
      ))}

      <ErrorText error={save.error ?? test.error} />
      {test.data && (
        <p role="status" className="text-[12px] text-muted">
          Sent to {test.data.to}. It should arrive in a moment.
        </p>
      )}
      {/* Changes are saved with the button: it stays in view while there are any. */}
      <div className={clsx("flex flex-wrap items-center justify-end gap-2", dirty && "sticky bottom-0 -mx-1 rounded-lg bg-bg/95 px-1 py-2 backdrop-blur")}>
        {dirty && <span className="mr-auto text-[12.5px] text-waiting">Not saved yet</span>}
        {save.isSuccess && !dirty && (
          <span role="status" className="mr-auto text-[12.5px] text-done">
            Saved
          </span>
        )}
        {v.email_configured && v.email && !dirty && (
          <Button onClick={() => test.mutate()} disabled={test.isPending}>
            <Send size={14} aria-hidden="true" /> Send a test email
          </Button>
        )}
        {dirty && (
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save notification settings
          </Button>
        )}
      </div>
    </form>
  );
}
