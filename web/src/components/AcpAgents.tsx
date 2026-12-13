import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Pencil, Plus, Trash2 } from "lucide-react";

import type { AcpAgent } from "../api";
import { acpAgentsQuery, useRemoveAcpAgent, useSaveAcpAgent } from "../queries";
import { ask } from "./Confirm";
import { SettingsIntro } from "./SettingsIntro";
import { Button, ErrorText, Field, Input, Textarea } from "./ui";

const lines = (text: string) =>
  text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

/** Settings → Agents, for admins: agents that speak the Agent Client Protocol, each a harness; sessions with them have no terminal. */
export function AcpAgents() {
  const agents = useQuery(acpAgentsQuery);
  const remove = useRemoveAcpAgent();
  // The agent being changed, a new one (null), or none.
  const [editing, setEditing] = useState<AcpAgent | null | undefined>(undefined);

  const del = async (a: AcpAgent) => {
    if (await ask({ title: `Remove ${a.name}?`, text: "New sessions can't use it. Its sessions that ended stay as they are.", confirm: "Remove", danger: true })) remove.mutate(a.slug);
  };

  return (
    <div className="flex flex-col gap-3">
      <SettingsIntro
        docs="tasks#adding-an-agent"
        action={
          editing === undefined && (
            <Button variant="ghost" onClick={() => setEditing(null)}>
              <Plus size={14} aria-hidden="true" /> Add an agent
            </Button>
          )
        }
      >
        Coding agents that speak the Agent Client Protocol, such as Gemini CLI or Goose: Stithy starts the command and talks to it, without a terminal.
      </SettingsIntro>
      <ErrorText error={agents.error ?? remove.error} />
      {agents.data && agents.data.length > 0 && (
        <ul aria-label="ACP agents" className="flex flex-col gap-2">
          {agents.data.map((a) => (
            <li key={a.slug} aria-label={a.name} className="flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-line bg-surface px-4 py-2">
              <span className="font-medium">{a.name}</span>
              <code className="min-w-0 flex-1 basis-40 truncate font-mono text-[12px] text-muted">{[a.command, ...a.args].join(" ")}</code>
              <div className="flex gap-1">
                <Button variant="ghost" aria-label={`Change ${a.name}`} onClick={() => setEditing(a)}>
                  <Pencil size={14} aria-hidden="true" />
                </Button>
                <Button variant="ghost" aria-label={`Remove ${a.name}`} onClick={() => void del(a)}>
                  <Trash2 size={14} aria-hidden="true" />
                </Button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {editing !== undefined && <AgentForm key={editing?.slug ?? "new"} agent={editing} onDone={() => setEditing(undefined)} />}
    </div>
  );
}

function AgentForm({ agent, onDone }: { agent: AcpAgent | null; onDone: () => void }) {
  const save = useSaveAcpAgent();
  const [name, setName] = useState(agent?.name ?? "");
  const [command, setCommand] = useState(agent?.command ?? "");
  const [args, setArgs] = useState(agent?.args.join("\n") ?? "");
  const [files, setFiles] = useState(agent?.files.join("\n") ?? "");
  const label = agent ? `Change ${agent.name}` : "Add an agent";

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate({ slug: agent?.slug ?? null, input: { name, command, args: lines(args), files: lines(files) } }, { onSuccess: onDone });
  };

  return (
    <form aria-label={label} onSubmit={submit} className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4">
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Name" htmlFor="acp-name" hint="As the agent pickers show it.">
          <Input id="acp-name" required value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Command" htmlFor="acp-command" hint="The program, on the agents' PATH or by its path.">
          <Input id="acp-command" required className="font-mono" placeholder="gemini" value={command} onChange={(e) => setCommand(e.target.value)} />
        </Field>
      </div>
      <Field label="Arguments" htmlFor="acp-args" hint="One per line: those that make it speak ACP, e.g. --experimental-acp.">
        <Textarea id="acp-args" rows={2} className="font-mono" value={args} onChange={(e) => setArgs(e.target.value)} />
      </Field>
      <Field label="Its files" htmlFor="acp-files" hint="One per line, where it keeps its settings and sign-in (~/.gemini): it may write there in the sandbox.">
        <Textarea id="acp-files" rows={2} className="font-mono" value={files} onChange={(e) => setFiles(e.target.value)} />
      </Field>
      <p role="note" className="text-[12.5px] text-muted">
        Its keys and other variables stay on each runner, never on the server: its person adds the command to <code className="font-mono">harness_programs</code> in the runner's <code className="font-mono">runner.toml</code> and sets them under <code className="font-mono">[env.{command.trim() || "its-command"}]</code>.
      </p>
      <ErrorText error={save.error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={save.isPending}>
          {save.isPending ? "Saving…" : agent ? "Save" : "Add"}
        </Button>
      </div>
    </form>
  );
}
