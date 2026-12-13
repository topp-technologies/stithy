import { useState } from "react";
import { queryOptions, useMutation, useQuery } from "@tanstack/react-query";
import { RefreshCw, Share2 } from "lucide-react";

import { api, type BlockResult } from "@/api";
import { EntryCard, ImportPicker, IssueList, Label, useLibraryChange } from "@/components/Library";
import { Button, ErrorText, Input, Select } from "@/components/ui";
import type { WorkflowEditorApi } from "@/workflowEditorApi";
import type { LibraryEntry } from "@/gen/LibraryEntry";
import type { TeamEntry } from "@/gen/TeamEntry";
import type { TeamEntryChange } from "@/gen/TeamEntryChange";
import type { TeamEntryKind } from "@/gen/TeamEntryKind";
import type { TeamEntrySave } from "@/gen/TeamEntrySave";
import type { TeamEntrySaved } from "@/gen/TeamEntrySaved";
import type { TeamUpdate } from "@/gen/TeamUpdate";
import type { TeamEntryFile } from "@/gen/TeamEntryFile";
import type { TeamEntryImport } from "@/gen/TeamEntryImport";
import { sessionQuery } from "@/auth";
import { projectsQuery } from "@/queries";
import { ScopeChip, ScopeSelect, scopeOf } from "./LibraryScope";

// The shared library: workflows and blocks shared with
// everyone on the server, a group, or a project's members, with versions.
// The library keeps a person's own; this adds what is shared: saved from
// the editor, kept in the marketplace under "Shared with you".

export const libraryQuery = queryOptions({
  queryKey: ["team-library"],
  queryFn: () => api<TeamEntry[]>("/team-library"),
});

/** On one of the user's own entries: sharing it, which moves it to "Shared with you". */
export function ShareEntry({ entry }: { entry: LibraryEntry }) {
  const [open, setOpen] = useState(false);
  const [scope, setScope] = useState("");
  const admin = useQuery(sessionQuery).data?.user.is_admin;

  const share = useLibraryChange((body: TeamEntryChange) => api<TeamEntrySaved>(`/team-library/${entry.id}`, { method: "PUT", body }));

  return (
    <div className="flex flex-col gap-2">
      <Button variant="ghost" onClick={() => setOpen((v) => !v)} aria-expanded={open} className="self-start !min-h-8 max-sm:!min-h-10">
        <Share2 size={14} aria-hidden="true" /> Share…
      </Button>
      {open && (
        <form
          aria-label={`Share ${entry.name}`}
          className="grid gap-3 sm:grid-cols-[1fr_auto] sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            share.mutate({ scope: scopeOf(scope) });
          }}
        >
          <Label text="Shared with">
            <ScopeSelect value={scope} onChange={setScope} admin={admin} />
          </Label>
          <Button type="submit" variant="primary" disabled={share.isPending} className="!min-h-9">
            Share
          </Button>
          <p className="text-[12px] text-muted sm:col-span-2">It moves to “Shared with you”: they can use it, and are told when you publish a new version.</p>
        </form>
      )}
      <ErrorText error={share.error} />
    </div>
  );
}

/** Saves the draft, or some of its columns, as a new shared entry or a new version of one. */
export function TeamSaveForm({ kind, ed, entries }: { kind: TeamEntryKind; ed: WorkflowEditorApi; entries: TeamEntry[] }) {
  const block = kind === "block";
  const states = ed.draft.states;
  const mine = entries.filter((e) => e.kind === kind && e.can_edit);
  // A library workflow it came from is offered first.
  const cameFrom = (ed.draft.origins ?? []).flatMap((o) => (o.kind !== "builtin" && o.kind === kind && mine.some((e) => e.id === o.id) ? [o.id] : []))[0];
  const [target, setTarget] = useState(block ? "" : (cameFrom ?? ""));
  const [name, setName] = useState(block ? "" : ed.draft.name);
  const [description, setDescription] = useState("");
  // A new version's description: the entry's until changed.
  const [versionText, setVersionText] = useState<string | null>(null);
  const [first, setFirst] = useState(states[1]?.id ?? "");
  const [last, setLast] = useState(states[1]?.id ?? "");
  const [done, setDone] = useState<string | null>(null);
  const [scope, setScope] = useState("");
  const admin = useQuery(sessionQuery).data?.user.is_admin;
  const projectName = useQuery(projectsQuery).data?.find((p) => p.id === ed.projectId)?.name;
  const columns = block ? { first, last } : {};
  const workflow = ed.draft;

  const check = useQuery({
    queryKey: ["team-library", "check", first, last, JSON.stringify(workflow)],
    queryFn: () =>
      api<TeamEntrySaved>("/team-library", {
        method: "POST",
        body: { kind, name: "check", workflow, first, last, dry_run: true } satisfies TeamEntrySave,
      }),
    enabled: block && !!first && !!last,
    retry: false,
  });

  const create = useLibraryChange((body: TeamEntrySave) => api<TeamEntrySaved>("/team-library", { method: "POST", body }));

  const publish = useLibraryChange((body: TeamEntryChange) =>
    api<TeamEntrySaved>(`/team-library/${target}`, { method: "PUT", body }),
  );

  const pending = create.isPending || publish.isPending;
  const next = mine.find((e) => e.id === target);

  // Once saved, the form is about that entry: saving again publishes its next version.
  const saved = (r: TeamEntrySaved) => {
    setDone(r.entry ? `Saved ${r.entry.name} v${r.entry.version}.` : "Saved.");

    if (r.entry) setTarget(r.entry.id);
    setDescription("");
    setVersionText(null);
  };

  const submit = () => {
    setDone(null);

    if (next) {
      const change: TeamEntryChange = { workflow, ...columns };

      if (versionText !== null) change.description = versionText.trim();
      publish.mutate(change, { onSuccess: saved });
    } else create.mutate({ kind, name, description, workflow, ...columns, scope: scopeOf(scope) }, { onSuccess: saved });
  };

  return (
    <form
      aria-label={block ? "Save columns as a block" : "Save this workflow in the library"}
      className="flex flex-col gap-3 rounded-lg border border-dashed border-line-strong p-3"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <p className="text-[13px] font-semibold text-fg">
        {block ? "Save columns as a block" : "Save this workflow in the library"}
      </p>
      {ed.dirty && (
        <p role="note" className="text-[12px] text-waiting">
          The editor has unsaved changes: this saves the workflow as it shows it, with them.
        </p>
      )}
      {block && (
        <div className="grid gap-3 sm:grid-cols-2">
          <Label text="First column">
            <Select aria-label="First column" value={first} onChange={(e) => setFirst(e.target.value)}>
              {states.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Label>
          <Label text="Last column">
            <Select aria-label="Last column" value={last} onChange={(e) => setLast(e.target.value)}>
              {states.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Label>
        </div>
      )}
      {block && <ErrorText error={check.error} />}
      {block && check.data && (
        <IssueList issues={check.data.issues} draft={ed.draft} title="What stays in this workflow" />
      )}
      {mine.length > 0 && (
        <Label text="Save as">
          <Select
            aria-label="Save as"
            value={target}
            onChange={(e) => {
              setTarget(e.target.value);
              setVersionText(null);
            }}
          >
            <option value="">{block ? "A new block" : "A new workflow"}</option>
            {mine.map((e) => (
              <option key={e.id} value={e.id}>
                {`Version ${e.version + 1} of ${e.name}`}
              </option>
            ))}
          </Select>
        </Label>
      )}
      {next && (
        <Label text="Description">
          <Input aria-label="Description" value={versionText ?? next.description} onChange={(e) => setVersionText(e.target.value)} />
        </Label>
      )}
      {!next && (
        <div className="grid gap-3 sm:grid-cols-2">
          <Label text="Name">
            <Input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
          </Label>
          <Label text="Description">
            <Input aria-label="Description" value={description} onChange={(e) => setDescription(e.target.value)} />
          </Label>
          <Label text="Shared with">
            <ScopeSelect value={scope} onChange={setScope} projectId={ed.projectId} projectName={projectName} admin={admin} />
          </Label>
        </div>
      )}
      <ErrorText error={create.error ?? publish.error} />
      <div className="flex flex-wrap items-center justify-end gap-2">
        {done && (
          <p role="status" className="mr-auto text-[12.5px] text-done">
            {done}
          </p>
        )}
        <Button type="submit" variant="primary" disabled={pending || (!next && !name.trim()) || (block && !!check.error)}>
          {next ? `Publish version ${next.version + 1}` : block ? "Save block" : "Save workflow"}
        </Button>
      </div>
    </form>
  );
}

/** A file picked to import: as a new entry, or a new version of one of the user's. */
function ImportForm({ file, entries, onDone }: { file: TeamEntryFile; entries: TeamEntry[]; onDone: () => void }) {
  const mine = entries.filter((e) => e.kind === file.kind && e.can_edit);
  const same = mine.find((e) => e.name.toLowerCase() === file.name.toLowerCase());
  const [target, setTarget] = useState(same?.id ?? "");
  const [name, setName] = useState(file.name);
  const [scope, setScope] = useState("");
  const admin = useQuery(sessionQuery).data?.user.is_admin;
  const run = useLibraryChange((body: TeamEntryImport) => api<TeamEntry>("/team-library/import", { method: "POST", body }));
  const kindName = { workflow: "workflow", block: "block", item: "item", plugin: "plugin" }[file.kind];

  return (
    <form
      aria-label="Import a file"
      className="flex flex-col gap-3 rounded-lg border border-accent/40 bg-accent-soft/20 p-3"
      onSubmit={(e) => {
        e.preventDefault();
        run.mutate(target ? { file, entry: target } : { file, name, scope: scopeOf(scope) }, { onSuccess: onDone });
      }}
    >
      <p className="text-[13px] font-semibold text-fg">
        Import the {kindName} “{file.name}”
      </p>
      {file.description && <p className="text-[12.5px] text-muted">{file.description}</p>}
      {mine.length > 0 && (
        <Label text="Import as">
          <Select aria-label="Import as" value={target} onChange={(e) => setTarget(e.target.value)}>
            <option value="">{`A new ${kindName}`}</option>
            {mine.map((e) => (
              <option key={e.id} value={e.id}>
                {`Version ${e.version + 1} of ${e.name}`}
              </option>
            ))}
          </Select>
        </Label>
      )}
      {!target && (
        <div className="grid gap-3 sm:grid-cols-2">
          <Label text="Name">
            <Input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
          </Label>
          <Label text="Shared with">
            <ScopeSelect value={scope} onChange={setScope} admin={admin} />
          </Label>
        </div>
      )}
      <ErrorText error={run.error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={run.isPending || (!target && !name.trim())}>
          Import
        </Button>
      </div>
    </form>
  );
}

/** The marketplace's Workflows or Blocks: those shared with one, with their versions and who added them; importing a file to share. */
export function TeamLibrarySection({ kind, query }: { kind: "workflow" | "block"; query: string }) {
  const library = useQuery(libraryQuery);
  const entries = library.data ?? [];
  const shown = entries.filter((e) => e.kind === kind && (!query || `${e.name} ${e.description}`.toLowerCase().includes(query)));
  const [file, setFile] = useState<TeamEntryFile | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const words = kind === "workflow" ? "workflows" : "blocks";

  return (
    <section aria-label="Shared with you" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-[15px] font-semibold">Shared with you</h2>
        {fileError && <p className="text-[12.5px] text-danger">{fileError}</p>}
        <ImportPicker<TeamEntryFile>
          onFile={(f) => {
            setFileError(null);
            setFile(f);
          }}
          onError={setFileError}
        />
      </div>
      <ErrorText error={library.error} />
      {file && <ImportForm key={file.name} file={file} entries={entries} onDone={() => setFile(null)} />}
      {library.isSuccess && !shown.length && (
        <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">
          {query ? `No shared ${words} match “${query}”.` : `No shared ${words} yet: share one of yours above, or save one as Shared from a workflow's editor.`}
        </p>
      )}
      {shown.length > 0 && (
        <ul aria-label={`Shared ${words}`} className="grid gap-3 lg:grid-cols-2">
          {shown.map((e) => (
            <EntryCard key={e.id} entry={e} base="/team-library" version={e.version} meta={<p className="text-[12px] text-subtle">by {e.author}</p>} removeText={`Remove “${e.name}” for everyone it's shared with?`}>
              <ScopeChip entry={e} />
            </EntryCard>
          ))}
        </ul>
      )}
    </section>
  );
}

/** Above the canvas: a library workflow or block this workflow came from has a newer version. */
export function TeamUpdates(ed: WorkflowEditorApi) {
  const [later, setLater] = useState<string[]>([]);
  const origins = ed.draft.origins ?? [];

  const updates = useQuery({
    queryKey: ["team-library", "updates", JSON.stringify(origins)],
    queryFn: () => api<TeamUpdate[]>("/team-library/updates", { method: "POST", body: { workflow: ed.draft } }),
    enabled: origins.length > 0,
  });

  const update = useMutation({
    mutationFn: (u: TeamUpdate) =>
      api<BlockResult>(`/team-library/${u.id}/update`, {
        method: "POST",
        body: { workflow: ed.draft, project: ed.projectId },
      }),
  });

  const shown = (updates.data ?? []).filter((u) => !later.includes(`${u.id}:${u.to}`));

  if (!origins.length || !shown.length) return null;

  return (
    <section aria-label="Library updates" className="border-b border-line bg-accent-soft/40 px-4 py-2 sm:px-5">
      {shown.map((u) => (
        <div key={u.id} className="flex flex-wrap items-center gap-2 py-0.5">
          <RefreshCw size={14} className="shrink-0 text-accent" aria-hidden="true" />
          <p className="mr-auto min-w-0 text-[13px] text-fg-2">
            The {u.kind === "block" ? "block" : "workflow"} <span className="font-medium">{u.name}</span> changed (v
            {u.from} → v{u.to}){u.summary && `: ${u.summary}`}
          </p>
          <Button
            variant="primary"
            disabled={update.isPending}
            onClick={() =>
              update.mutate(u, {
                onSuccess: (r) => {
                  ed.setDraft(r.workflow);
                  ed.showIssues(`${u.name} to v${u.to}`, r.issues, r.workflow, "updating");
                },
              })
            }
            className="!min-h-8 max-sm:!min-h-10"
          >
            Update
          </Button>
          <Button variant="ghost" onClick={() => setLater((l) => [...l, `${u.id}:${u.to}`])} className="!min-h-8 max-sm:!min-h-10">
            Not now
          </Button>
        </div>
      ))}
      <ErrorText error={update.error} />
    </section>
  );
}
