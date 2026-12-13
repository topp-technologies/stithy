import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Bot, Lock, Pencil, Plus, Trash2 } from "lucide-react";

import type { AgentSpec, LibraryInput, LibraryItemView } from "../api";
import { modelName } from "../models";
import { chosenModes } from "../modes";
import { libraryQuery, useDeleteLibraryItem, useSaveLibraryItem } from "../queries";
import { Dialog, DialogFooter } from "./Dialog";
import { ModelPicker } from "./ModelPicker";
import { ProfilePicker } from "./ProfilePicker";
import { PluginTools } from "./PluginTools";
import { SettingsIntro } from "./SettingsIntro";
import { Button, ErrorText, Field, Input, Select, Textarea } from "./ui";
import { ask } from "./Confirm";
import { harnessCatalog, harnessName, harnessOf, preferredHarness } from "../harness";

const blank = (): LibraryInput => ({
  name: "",
  description: "",
  harness: preferredHarness(),
  access: "edit",
  sandbox: "inherit",
  instructions: "",
  subagents: [],
});

const codeReviewer = (): LibraryInput => ({
  name: "code-reviewer",
  description: "Reviews a task's changes against the team's guidelines and reports what to fix",
  harness: preferredHarness(),
  access: "read_only",
  sandbox: "inherit",
  instructions: `You review code; you don't change it. Your access is read-only.

Look at the task, its plan if there is one, and the changes on the branch (\`git diff\` against the base branch, \`git log\`). Check:

- Correctness: does it do what the task asks, including edge cases and errors?
- Tests: are the changes covered, and do the tests check behaviour rather than details?
- Security: input handling, secrets, permissions.
- Scope: nothing unrelated changed, no leftover debugging or dead code.
- Readability: names, structure, and comments where the code isn't obvious.

Report each finding with file:line, what is wrong and what to do instead. Separate what must change from suggestions. End with a verdict: approve, or changes needed.`,
  subagents: [],
});

/** The ready-made agents of every project. */
export function Agents({ canEdit }: { canEdit: boolean }) {
  const items = useQuery(libraryQuery());
  const remove = useDeleteLibraryItem();
  const [editing, setEditing] = useState<{ input: LibraryInput; id?: string } | null>(null);
  const all = items.data ?? [];

  return (
    <div className="flex flex-col gap-3">
      <SettingsIntro
        docs="library"
        action={
          canEdit && (
            <div className="flex flex-wrap gap-2">
              {items.isSuccess && !all.some((i) => i.name === "code-reviewer") && (
                <Button variant="ghost" onClick={() => setEditing({ input: codeReviewer() })}>
                  Add example: Code reviewer
                </Button>
              )}
              <Button onClick={() => setEditing({ input: blank() })}>
                <Plus size={14} aria-hidden="true" /> New agent
              </Button>
            </div>
          )
        }
      >
        Ready-made agents to pick when you start a session or in a workflow step.
      </SettingsIntro>
      <ErrorText error={items.error ?? remove.error} />
      {items.isSuccess && all.length === 0 && (
        <p className="text-[12px] text-muted">No agents yet. An agent is, for example, a read-only code reviewer with its review guidelines.</p>
      )}
      <ul className="flex flex-col gap-2" aria-label="Agents">
        {all.map((item) => (
          <li key={item.id} className="flex items-start gap-3 rounded-xl border border-line bg-surface px-4 py-3">
            <Bot size={16} className="mt-0.5 shrink-0 text-subtle" aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <span className="font-mono text-[13px] font-medium">{item.name}</span>
                <span className="rounded-full border border-line px-2 text-[11px] text-muted">{harnessName(item.harness)}</span>
                {item.access === "read_only" && (
                  <span className="rounded-full border border-line px-2 text-[11px] text-muted">
                    <Lock size={10} className="mr-1 inline" aria-hidden="true" />
                    read only
                  </span>
                )}
              </p>
              <p className="mt-0.5 text-[12.5px] text-muted">{summary(item)}</p>
            </div>
            {item.editable && (
              <div className="flex shrink-0 gap-1">
                <Button variant="ghost" aria-label={`Edit ${item.name}`} onClick={() => setEditing({ input: toInput(item), id: item.id })}>
                  <Pencil size={14} aria-hidden="true" />
                </Button>
                <Button
                  variant="ghost"
                  aria-label={`Delete ${item.name}`}
                  onClick={async () => (await ask({ title: `Delete the agent “${item.name}”?`, text: "Running sessions keep what they started with.", confirm: "Delete", danger: true })) && remove.mutate(item.id)}
                >
                  <Trash2 size={14} aria-hidden="true" />
                </Button>
              </div>
            )}
          </li>
        ))}
      </ul>

      {editing && <AgentDialog initial={editing.input} id={editing.id} items={all} onClose={() => setEditing(null)} />}
    </div>
  );
}

function summary(item: LibraryItemView): string {
  const parts = [item.description || "No description"];

  if (item.model) parts.push(modelName(item.model));

  if (item.subagents.length) parts.push(item.subagents.length === 1 ? "1 sub-agent" : `${item.subagents.length} sub-agents`);

  return parts.join(" · ");
}

function toInput(item: LibraryItemView): LibraryInput {
  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  const { id, project_id, created_by, created_at, updated_at, editable, overridden, ...input } = item;

  return input;
}

/** Creates or edits one agent. */
function AgentDialog({ initial, id, items, onClose }: { initial: LibraryInput; id?: string; items: LibraryItemView[]; onClose: () => void }) {
  const save = useSaveLibraryItem();
  const [agent, setAgent] = useState<LibraryInput>(initial);
  const set = (patch: Partial<LibraryInput>) => setAgent((a) => ({ ...a, ...patch }));
  const others = [...new Set(items.map((i) => i.name))].filter((n) => n !== agent.name);

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    save.mutate({ ...agent, id }, { onSuccess: onClose });
  };

  return (
    <Dialog open onClose={onClose} title={id ? `Edit agent “${initial.name}”` : "New agent"} wide>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <Field label="Name" htmlFor="lib-name" hint="Lowercase letters, digits, - and _. Workflows and agents refer to it by this name.">
          <Input
            id="lib-name"
            required
            maxLength={64}
            pattern="[a-z0-9][a-z0-9_\-]*"
            value={agent.name}
            // "Code Reviewer" becomes code-reviewer as it's typed, not a refusal on save.
            onChange={(e) => set({ name: e.target.value.toLowerCase().replace(/\s/g, "-") })}
            placeholder="code-reviewer"
            className="font-mono"
          />
        </Field>
        <Field label="Description" htmlFor="lib-description" hint="What the agent is for; other agents read it when they pick one to hand work to.">
          <Input id="lib-description" value={agent.description} onChange={(e) => set({ description: e.target.value })} />
        </Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Harness" htmlFor="lib-harness">
            <Select
              id="lib-harness"
              value={agent.harness}
              onChange={(e) => set({ harness: harnessOf(e.target.value), model: undefined, profile: undefined, mode: undefined })}
            >
              {harnessCatalog()
                .filter((h) => !h.tutorial_only || h.id === agent.harness)
                .map((h) => (
                  <option key={h.id} value={h.id}>
                    {h.name}
                  </option>
                ))}
            </Select>
          </Field>
          <Field label="Model" htmlFor="lib-model">
            <ModelPicker id="lib-model" harness={agent.harness} value={agent.model ?? ""} unrestricted onChange={(m) => set({ model: m || undefined })} />
          </Field>
          <Field label="Profile" htmlFor="lib-profile" hint="Launch options such as thinking, from the starting user's profiles.">
            <ProfilePicker id="lib-profile" by="name" harness={agent.harness} value={agent.profile ?? ""} onChange={(p) => set({ profile: p || undefined })} />
          </Field>
          <Field label="Mode" htmlFor="lib-mode">
            <Select id="lib-mode" value={agent.mode ?? ""} onChange={(e) => set({ mode: e.target.value || undefined })}>
              <option value="">The harness's default</option>
              {chosenModes(agent.harness).map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}: {m.description.toLowerCase()}
                  </option>
                ))}
            </Select>
          </Field>
        </div>
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1.5 text-subtle">What it may do</legend>
          {(
            [
              ["read_only", "Read only", "Reads files and runs commands that only read. Stithy blocks every change, whatever the mode."],
              ["edit", "Can change files", "As the mode and the harness's permissions allow."],
            ] as const
          ).map(([value, label, hint]) => (
            <label key={value} className="flex items-start gap-2.5">
              <input
                type="radio"
                name="lib-access"
                value={value}
                checked={agent.access === value}
                onChange={() => set({ access: value })}
                className="mt-1 size-4 accent-accent"
              />
              <span>
                {label}
                <span className="block text-[12px] text-subtle">{hint}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <Field
          label="Sandbox"
          htmlFor="lib-sandbox"
          hint={
            agent.sandbox === "off"
              ? "Not sandboxed: it can change any file and read every file its account can, your home folder included."
              : "As the project says: by default it can change only its worktree, and your home folder is hidden."
          }
        >
          <Select id="lib-sandbox" value={agent.sandbox} /* SAFETY: the options are the sandbox settings. */ onChange={(e) => set({ sandbox: e.target.value as AgentSpec["sandbox"] })}>
            <option value="inherit">As the project says (sandboxed by default)</option>
            <option value="off">Never sandboxed</option>
          </Select>
        </Field>
        <Field label="Instructions (Markdown)" htmlFor="lib-instructions" hint="Its guidelines; added to the system prompt.">
          <Textarea
            id="lib-instructions"
            rows={10}
            value={agent.instructions}
            onChange={(e) => set({ instructions: e.target.value })}
            className="font-mono text-[12.5px]"
          />
        </Field>
        <PluginTools
          projectId={items.find((i) => i.id === id)?.project_id ?? undefined}
          value={agent.leave_out ?? []}
          onChange={(leave_out) => set({ leave_out })}
          intro="What the plugins used in its project give agents. It gets those that are ticked; a plugin's tools added later are ticked until you untick them."
        />
        <Checklist
          label="Sub-agents it can hand work to"
          empty="No other agents yet."
          options={others}
          value={agent.subagents}
          onChange={(subagents) => set({ subagents })}
        />
        <DialogFooter>
        <ErrorText error={save.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={save.isPending || !agent.name.trim()}>
            {id ? "Save" : "Add agent"}
          </Button>
        </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}

function Checklist({
  label,
  empty,
  options,
  value,
  onChange,
}: {
  label: string;
  empty: string;
  options: string[];
  value: string[];
  onChange: (value: string[]) => void;
}) {
  const all = [...new Set([...options, ...value])];

  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className="mb-1 text-subtle">{label}</legend>
      {all.length === 0 && <p className="text-[12px] text-muted">{empty}</p>}
      <div className="flex flex-wrap gap-x-4 gap-y-1.5">
        {all.map((n) => (
          <label key={n} className="flex items-center gap-2 font-mono text-[12.5px]">
            <input
              type="checkbox"
              checked={value.includes(n)}
              onChange={(e) => onChange(e.target.checked ? [...value, n] : value.filter((v) => v !== n))}
              className="size-4 accent-accent"
            />
            {n}
            {!options.includes(n) && <span className="font-sans text-[11px] text-waiting">missing</span>}
          </label>
        ))}
      </div>
    </fieldset>
  );
}
