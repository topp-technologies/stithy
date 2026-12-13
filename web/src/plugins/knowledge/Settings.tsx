import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../../api";
import { LabelEditor } from "../../components/Labels";
import { labels } from "../../sensitivity";
import { Button, ErrorText, Field, Input, Select, Textarea } from "../../components/ui";
import { frame } from "../frame";
import { knowledgeQuery, mcpToolsQuery, useKnowledgeSettings } from "./queries";
import type { KnowledgeSettings, McpServerTools } from "./types";

/** How a project's knowledge is written (the agents' guidelines, its categories) and what an agent starts with. */
export function KnowledgeSettingsForm({ projectId }: { projectId: string }) {
  const view = useQuery(knowledgeQuery(projectId, { state: "proposed" }));
  const canEdit = view.data?.can_manage ?? false;
  const save = useKnowledgeSettings(projectId);
  const [draft, setDraft] = useState<KnowledgeSettings | null>(null);
  const value = draft ?? view.data?.settings;
  // An organisation's policy may raise labels to a floor.
  const floor = Math.max(0, labels.findIndex((l) => l.label === view.data?.min_label));

  if (!value) return <ErrorText error={view.error} />;

  const set = (patch: Partial<KnowledgeSettings>) => {
    save.reset();
    setDraft({ ...value, ...patch });
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate(value, { onSuccess: () => setDraft(null) });
  };

  return (
    <form aria-label="Knowledge" onSubmit={submit} className="flex flex-col gap-4 rounded-xl border border-line bg-surface p-4">
      <p className="text-subtle">
        What the project's tasks learned, kept as short facts with their sources in its{" "}
        <button type="button" onClick={() => void frame().go(`/p/${projectId}/views/knowledge/entries`)} className="text-accent hover:underline">
          Knowledge
        </button>
        . Agents propose entries in the way below; you review them.
      </p>
      <fieldset disabled={!canEdit} className="flex flex-col gap-4">
        <Field label="Guidelines for agents" htmlFor="kn-guidelines" hint="How an entry is written. Agents get it with the list at their start and when they propose one.">
          <Textarea id="kn-guidelines" rows={3} value={value.guidelines} onChange={(e) => set({ guidelines: e.target.value })} />
        </Field>
        <Field label="Categories" htmlFor="kn-categories" hint="Every entry has one. Answers to agents' questions go to Decision.">
          <LabelEditor id="kn-categories" noun="category" value={value.categories} onChange={(categories) => set({ categories })} />
        </Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Longest text an agent proposes" htmlFor="kn-max" hint="In characters (100 to 4000); a longer proposal is sent back to be shortened.">
            <Input id="kn-max" type="number" min={100} max={4000} value={value.max_chars} onChange={(e) => set({ max_chars: Number(e.target.value) })} />
          </Field>
          <Field label="List at an agent's start" htmlFor="kn-index" hint="In tokens (about 4 characters each; 0 to 8000): the titles most likely to matter. Agents search for the rest.">
            <Input id="kn-index" type="number" min={0} max={8000} value={value.index_tokens} onChange={(e) => set({ index_tokens: Number(e.target.value) })} />
          </Field>
          <Field
            label="Label of new entries"
            htmlFor="kn-label"
            hint={`Which models may read an entry unless it says otherwise; where models run is in Settings → Agents → Models.${floor > 0 ? ` Your organisation's policy: at least ${labels[floor]?.name}.` : ""}`}
          >
            <Select id="kn-label" value={value.default_label} onChange={(e) => set({ default_label: labels.find((l) => l.label === e.target.value)?.label ?? value.default_label })}>
              {/* Below the policy's floor: not offered (a phone's picker shows disabled ones as choices). */}
              {labels.flatMap((l, i) =>
                i >= floor || l.label === value.default_label
                  ? [
                      <option key={l.label} value={l.label}>
                        {l.name}: {l.hint.toLowerCase()}
                      </option>,
                    ]
                  : [],
              )}
            </Select>
          </Field>
        </div>
        {canEdit && <McpSafeTools projectId={projectId} safe={value.mcp_safe} onChange={(mcp_safe) => set({ mcp_safe })} />}
      </fieldset>
      <ErrorText error={save.error} />
      {canEdit && (
        <div className="flex items-center justify-end gap-2">
          {save.isSuccess && !draft && (
            <p role="status" className="mr-auto text-[12.5px] text-subtle">
              Saved.
            </p>
          )}
          {draft && <Button onClick={() => setDraft(null)}>Discard</Button>}
          <Button type="submit" variant="primary" disabled={!draft || save.isPending}>
            Save
          </Button>
        </div>
      )}
    </form>
  );
}

/**
 * The MCP tools Stithy may call again to check a source: the ones the
 * project's sources came from, and what its .mcp.json servers list. Nothing
 * is called before an owner ticks it; tools the server marks read-only are
 * ticked as a suggestion, saved only with Save.
 */
function McpSafeTools({ projectId, safe, onChange }: { projectId: string; safe: string[]; onChange: (safe: string[]) => void }) {
  const view = useQuery(mcpToolsQuery(projectId));
  const [found, setFound] = useState<Record<string, McpServerTools>>({});
  const [finding, setFinding] = useState(false);
  const data = view.data;

  if (!data) return <ErrorText error={view.error} />;

  const rows = new Map<string, { server: string; tool: string; sources: number; known: boolean; readOnly?: boolean }>();

  // What is ticked shows also before the servers are asked again.
  for (const key of safe) {
    const [server = "", ...rest] = key.split("/");

    rows.set(key, { server, tool: rest.join("/"), sources: 0, known: data.servers.includes(server) });
  }

  for (const u of data.used) rows.set(`${u.server}/${u.tool}`, { server: u.server, tool: u.tool, sources: u.sources, known: u.known });

  for (const [server, listed] of Object.entries(found)) {
    for (const t of listed.tools) {
      const key = `${server}/${t.name}`;

      rows.set(key, { server, tool: t.name, sources: rows.get(key)?.sources ?? 0, known: true, readOnly: t.read_only });
    }
  }

  const toggle = (key: string, on: boolean) => onChange(on ? [...safe, key] : safe.filter((k) => k !== key));

  // Each server lists its tools; read-only ones are ticked as a suggestion.
  const find = async () => {
    setFinding(true);
    const next: Record<string, McpServerTools> = {};

    for (const server of data.servers) {
      try {
        next[server] = await api<McpServerTools>(`/projects/${projectId}/knowledge/mcp-tools/${encodeURIComponent(server)}`);
      } catch (e) {
        next[server] = { tools: [], error: e instanceof Error ? e.message : String(e) };
      }
    }

    setFound(next);
    setFinding(false);
    const suggested = Object.entries(next).flatMap(([server, l]) => l.tools.flatMap((t) => (t.read_only ? [`${server}/${t.name}`] : [])));
    const added = suggested.filter((k) => !safe.includes(k));

    if (added.length > 0) onChange([...safe, ...added]);
  };

  return (
    <div role="group" aria-label="MCP tools called again" className="flex flex-col gap-2">
      <p className="text-[13px] font-medium text-fg-2">MCP tools called again to check sources</p>
      <p className="text-[12px] text-subtle">
        A source an agent took from an MCP tool is checked by calling the tool again with the agent's arguments, in the project's sandbox as the account of whoever's agent called it. Only ticked tools are
        called: tick the ones that only read. Stithy calls the servers in the project's <code className="font-mono text-fg-2">.mcp.json</code> (a command, or an address with a token from the
        environment); servers that sign in with OAuth aren't called, and their sources are checked by the page they lead to.
      </p>
      {data.error && <p className="text-[12px] text-danger">{data.error}</p>}
      {rows.size === 0 && <p className="text-[12.5px] text-muted">{data.servers.length ? "No source came from an MCP tool yet." : "No source came from an MCP tool yet, and the project has no .mcp.json."}</p>}
      {rows.size > 0 && (
        <ul className="flex flex-col">
          {[...rows.entries()]
            .sort(([a], [b]) => a.localeCompare(b))
            .map(([key, r]) => (
              <li key={key}>
                <label className="flex min-h-9 flex-wrap items-center gap-x-2 text-[13px]">
                  <input type="checkbox" className="size-4 accent-accent" checked={safe.includes(key)} onChange={(e) => toggle(key, e.target.checked)} />
                  <span className="font-mono text-[12.5px] [overflow-wrap:anywhere]">
                    {r.server} › {r.tool}
                  </span>
                  {r.sources > 0 && <span className="text-[11.5px] text-subtle">{r.sources === 1 ? "1 source" : `${r.sources} sources`}</span>}
                  {r.readOnly && <span className="text-[11.5px] text-subtle">read-only, its server says</span>}
                  {!r.known && <span className="text-[11.5px] text-[#f5d59a]">not in .mcp.json: not called</span>}
                </label>
              </li>
            ))}
        </ul>
      )}
      {Object.entries(found).flatMap(([server, l]) =>
        l.error
          ? [
              <p key={server} className="text-[12px] text-danger [overflow-wrap:anywhere]">
                {server}: {l.error}
              </p>,
            ]
          : [],
      )}
      {data.servers.length > 0 && (
        <Button className="self-start" disabled={finding} onClick={() => void find()} title="Starts each server of .mcp.json as you, and lists its tools">
          {finding ? "Asking the servers…" : "Find read-only tools"}
        </Button>
      )}
    </div>
  );
}
