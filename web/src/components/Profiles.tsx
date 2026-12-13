import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Pencil, Plus, Trash2, X } from "lucide-react";

import type { FlagSpec, Profile, ProfileSpec } from "../api";
import { modelName } from "../models";
import { profilesQuery, useDeleteProfile, useSaveProfile } from "../queries";
import { Dialog, DialogFooter } from "./Dialog";
import { ModelPicker } from "./ModelPicker";
import { SettingsIntro } from "./SettingsIntro";
import { Button, ErrorText, Field, Input, Select, Textarea } from "./ui";
import { ask } from "./Confirm";
import { jsonObject, parseJson, type JsonObject } from "../parse";
import { harnessCatalog, harnessDescriptor, harnessName, harnessOf, preferredHarness } from "../harness";
import { startModes, startsAsChat } from "../modes";


/** Settings section: the user's launch profiles. */
export function Profiles() {
  const profiles = useQuery(profilesQuery);
  const remove = useDeleteProfile();
  const [editing, setEditing] = useState<Profile | "new" | null>(null);

  return (
    <>
      <SettingsIntro
        docs="library#profiles-and-models"
        action={
          <Button onClick={() => setEditing("new")}>
            <Plus size={14} aria-hidden="true" /> New profile
          </Button>
        }
      >
        Launch options (model, mode, thinking, settings) to pick for a session.
      </SettingsIntro>
      <ErrorText error={profiles.error ?? remove.error} />
      {profiles.data?.length === 0 && <p className="text-[12px] text-muted">No profiles yet.</p>}
      {profiles.data?.map((p) => (
        <div key={p.id} className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3">
          <div className="min-w-0 flex-1">
            <p className="truncate font-medium">{p.name}</p>
            <p className="truncate text-[12px] text-muted">{describe(p)}</p>
          </div>
          <Button variant="ghost" aria-label={`Edit ${p.name}`} onClick={() => setEditing(p)}>
            <Pencil size={14} aria-hidden="true" />
          </Button>
          <Button
            variant="ghost"
            aria-label={`Delete ${p.name}`}
            onClick={async () => (await ask({ title: `Delete the profile “${p.name}”?`, text: "Sessions started with it keep running.", confirm: "Delete", danger: true })) && remove.mutate(p.id)}
          >
            <Trash2 size={14} aria-hidden="true" />
          </Button>
        </div>
      ))}
      {editing && <ProfileDialog profile={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
    </>
  );
}

function describe(p: Profile): string {
  const parts: string[] = [harnessName(p.harness)];
  parts.push(p.model ? modelName(p.model) : "default model");

  if (p.permission_mode) parts.push(p.permission_mode);

  if (p.thinking) parts.push(`${(harnessDescriptor(p.harness)?.thinking_label ?? "Thinking").toLowerCase()} ${p.thinking}`);
  const keys = Object.keys(p.settings);

  if (keys.length) parts.push(`settings: ${keys.join(", ")}`);

  if (p.args.length) parts.push(p.args.filter((a) => a.startsWith("--")).join(" "));

  return parts.join(" · ");
}

interface FlagRow {
  flag: string;
  value: string;
}

/** Splits argv into flag rows using the allowlist (unknown flags stay as rows; the server refuses them). */
function toRows(args: string[], flags: FlagSpec[]): FlagRow[] {
  const rows: FlagRow[] = [];

  for (let i = 0; i < args.length; i++) {
    const flag = args[i]!;
    const takesValue = flags.find((f) => f.flag === flag)?.value;
    rows.push({ flag, value: takesValue ? (args[++i] ?? "") : "" });
  }

  return rows;
}

function toArgs(rows: FlagRow[], flags: FlagSpec[]): string[] {
  return rows.flatMap((r) => (flags.find((f) => f.flag === r.flag)?.value ? [r.flag, r.value] : [r.flag]));
}

function ProfileDialog({ profile, onClose }: { profile: Profile | null; onClose: () => void }) {
  const save = useSaveProfile();

  const [spec, setSpec] = useState<ProfileSpec>(
    profile ?? { name: "", harness: preferredHarness(), model: null, permission_mode: null, thinking: null, settings: {}, args: [], terminal: false },
  );

  const harness = harnessDescriptor(spec.harness);
  const flags = harness?.flags ?? [];
  const [rows, setRows] = useState<FlagRow[] | null>(null);
  const flagRows = rows ?? toRows(spec.args, flags);

  const [settingsText, setSettingsText] = useState(() =>
    Object.keys(spec.settings).length ? JSON.stringify(spec.settings, null, 2) : "",
  );

  const settingsError = parseSettings(settingsText).error;
  const set = (patch: Partial<ProfileSpec>) => setSpec((s) => ({ ...s, ...patch }));

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const parsed = parseSettings(settingsText);

    if (parsed.error) return;
    save.mutate(
      { ...spec, id: profile?.id, settings: parsed.value, args: toArgs(flagRows, flags) },
      { onSuccess: onClose },
    );
  };

  return (
    <Dialog open onClose={onClose} title={profile ? `Edit profile “${profile.name}”` : "New profile"} wide>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-[1fr_11rem]">
          <Field label="Name" htmlFor="pf-name" hint="Workflows and agents refer to the profile by its name.">
            <Input id="pf-name" required maxLength={60} value={spec.name} onChange={(e) => set({ name: e.target.value })} placeholder="Careful review" />
          </Field>
          <Field label="Harness" htmlFor="pf-harness">
            <Select
              id="pf-harness"
              value={spec.harness}
              onChange={(e) => {
                const harness = harnessOf(e.target.value);
                setRows([]);
                setSettingsText("");
                set({ harness, model: null, permission_mode: null, thinking: null, args: [], terminal: false });
              }}
            >
              {harnessCatalog()
                .filter((h) => !h.tutorial_only)
                .map((h) => (
                  <option key={h.id} value={h.id}>
                    {h.name}
                  </option>
                ))}
            </Select>
          </Field>
        </div>
        {harness?.chat && (
          <Field label="Runs as" htmlFor="pf-runs-as" hint="A chat needs no terminal; in a terminal you can attach to it, also over SSH.">
            <Select id="pf-runs-as" value={spec.terminal ? "terminal" : "chat"} onChange={(e) => set({ terminal: e.target.value === "terminal", permission_mode: null })}>
              <option value="chat">A chat</option>
              <option value="terminal">A terminal</option>
            </Select>
          </Field>
        )}
        <Field label="Model" htmlFor="pf-model" hint="Model limits from Settings → Agents → Models still apply when a session starts.">
          <ModelPicker id="pf-model" harness={spec.harness} value={spec.model ?? ""} unrestricted onChange={(m) => set({ model: m || null })} />
        </Field>
        <div className="grid gap-4 sm:grid-cols-2">
          {harness?.modes.length ? (
            <Field label="Mode" htmlFor="pf-mode">
              <Select id="pf-mode" value={spec.permission_mode ?? ""} onChange={(e) => set({ permission_mode: e.target.value || null })}>
                <option value="">From the harness settings</option>
                {startModes(spec.harness, startsAsChat(spec.harness, spec.terminal)).map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}: {m.description.toLowerCase()}
                  </option>
                ))}
              </Select>
            </Field>
          ) : null}
          <Field label={harness?.thinking_label ?? "Thinking"} htmlFor="pf-thinking">
            <Select id="pf-thinking" value={spec.thinking ?? ""} onChange={(e) => set({ thinking: e.target.value || null })}>
              <option value="">From the harness settings</option>
              {harness?.thinking_levels.map((l) => (
                <option key={l} value={l}>
                  {l}
                </option>
              ))}
            </Select>
          </Field>
        </div>

        <div className="flex flex-col gap-2">
          <p className="text-subtle">Extra options</p>
          {flagRows.map((row, i) => {
            const spec = flags.find((f) => f.flag === row.flag);
            const update = (r: FlagRow) => setRows(flagRows.map((x, j) => (j === i ? r : x)));

            return (
              <div key={i} className="flex flex-wrap items-center gap-2 sm:flex-nowrap">
                <Select
                  aria-label="Option"
                  value={row.flag}
                  onChange={(e) => update({ flag: e.target.value, value: "" })}
                  className="font-mono text-[12.5px] sm:w-56"
                >
                  {flags.map((f) => (
                    <option key={f.flag} value={f.flag}>
                      {f.flag}
                    </option>
                  ))}
                </Select>
                {spec?.value ? (
                  <Input
                    aria-label={`Value for ${row.flag}`}
                    value={row.value}
                    required
                    placeholder={spec.help}
                    onChange={(e) => update({ ...row, value: e.target.value })}
                    className="min-w-0 flex-1 font-mono text-[12.5px]"
                  />
                ) : (
                  <p className="min-w-0 flex-1 text-[12px] text-muted">{spec?.help}</p>
                )}
                <Button variant="ghost" aria-label="Remove option" onClick={() => setRows(flagRows.filter((_, j) => j !== i))}>
                  <X size={14} aria-hidden="true" />
                </Button>
              </div>
            );
          })}
          <div>
            <Button disabled={!flags.length} onClick={() => setRows([...flagRows, { flag: flags[0]!.flag, value: "" }])}>
              <Plus size={14} aria-hidden="true" /> Add option
            </Button>
          </div>
          <p className="text-[12px] text-subtle">Only a fixed set of command-line options is available, so a profile can't change how Stithy runs the agent.</p>
        </div>

        {harness?.settings && (
          <Field
            label="Extra settings (JSON)"
            htmlFor="pf-settings"
            hint={'Merged into the session\'s settings, over your own: e.g. {"env": {…}} or {"permissions": {"allow": […]}}. Stithy\'s hooks are added, not replaced.'}
          >
            <Textarea
              id="pf-settings"
              rows={6}
              spellCheck={false}
              value={settingsText}
              onChange={(e) => setSettingsText(e.target.value)}
              placeholder={'{\n  "env": { "MAX_THINKING_TOKENS": "16000" }\n}'}
              className="font-mono text-[12.5px]"
            />
            {settingsError && <p className="text-[12px] text-[#f2a7a7]">{settingsError}</p>}
          </Field>
        )}

        <DialogFooter>
        <ErrorText error={save.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={save.isPending || !!settingsError || !spec.name.trim()}>
            {profile ? "Save" : "Create profile"}
          </Button>
        </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

/** A profile's settings, or why the text isn't a JSON object. */
interface ParsedSettings {
  value: JsonObject;
  error?: string;
}

function parseSettings(source: string): ParsedSettings {
  if (!source.trim()) return { value: {} };

  try {
    const value = jsonObject(parseJson(source));

    return value ? { value } : { value: {}, error: "Must be a JSON object." };
  } catch (e) {
    return { value: {}, error: e instanceof Error ? e.message : "Invalid JSON." };
  }
}
