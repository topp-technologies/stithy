import clsx from "clsx";
import { useRef, useState, type ReactNode } from "react";
import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, ChevronRight, Download, Library as LibraryIcon, Store, Upload } from "lucide-react";

import { api, ApiError, type BlockIssue, type Workflow } from "../api";
import { useMultiUser } from "../system";
import { libraryQuery, ShareEntry, TeamSaveForm } from "../team/TeamLibrary";
import type { WorkflowEditorApi } from "../workflowEditorApi";
import type { LibraryChange } from "../gen/LibraryChange";
import type { LibraryEntry } from "../gen/LibraryEntry";
import type { LibraryFile } from "../gen/LibraryFile";
import type { LibraryImport } from "../gen/LibraryImport";
import type { LibraryKind } from "../gen/LibraryKind";
import type { LibrarySave } from "../gen/LibrarySave";
import type { LibrarySaved } from "../gen/LibrarySaved";
import { Dialog } from "./Dialog";
import { Button, ErrorText, Input, Select } from "./ui";
import { ask } from "./Confirm";

// The library: workflows and blocks a person keeps for themselves, to use
// in any project (New workflow → Start from, Add block). The editor saves to
// it; the marketplace's Workflows and Blocks keep it. Where several people
// sign in, also the ones shared with others (team/TeamLibrary.tsx).

export const ownLibraryQuery = queryOptions({
  queryKey: ["templates"],
  queryFn: () => api<LibraryEntry[]>("/templates"),
});

/** A change to the library: both lists are read again, as sharing moves an entry between them. */
export function useLibraryChange<T, R>(fn: (body: T) => Promise<R>) {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: fn,
    onSuccess: () => Promise.all([qc.invalidateQueries({ queryKey: ["templates"] }), qc.invalidateQueries({ queryKey: ["team-library"] })]),
  });
}

/** The column names of an entry, as chips. */
export function ColumnChips({ names }: { names: string[] }) {
  return (
    <ol aria-label="Columns" className="flex flex-wrap items-center gap-1">
      {names.map((n, i) => (
        <li key={`${i}-${n}`} className="flex items-center gap-1">
          {i > 0 && <ChevronRight size={12} className="text-subtle" aria-hidden="true" />}
          <span className="rounded-full border border-line-strong bg-surface px-2 py-0.5 text-[12px] text-fg-2">{n}</span>
        </li>
      ))}
    </ol>
  );
}

export function Label({ text, children }: { text: string; children: ReactNode }) {
  return (
    <label className="flex min-w-0 flex-col gap-1.5">
      <span className="text-[12.5px] font-medium text-fg-2">{text}</span>
      {children}
    </label>
  );
}

export function IssueList({ issues, draft, title }: { issues: BlockIssue[]; draft: Workflow; title: string }) {
  const name = (id: string) => draft.states.find((s) => s.id === id)?.name ?? id;

  if (!issues.length) return null;

  return (
    <div aria-label={title} role="group" className="rounded-lg bg-waiting-soft/40 px-3 py-2">
      <p className="text-[12.5px] font-medium text-waiting">{title}</p>
      <ul className="mt-1 flex flex-col gap-1">
        {issues.map((i, k) => (
          <li key={k} className="flex items-start gap-1.5 text-[12.5px] text-fg-2">
            <AlertTriangle size={13} className="mt-0.5 shrink-0 text-waiting" aria-hidden="true" />
            <span>
              <span className="font-medium">{name(i.state)}</span>: {i.text}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

const fileName = (name: string) => `${name.replace(/[^\w.-]+/g, "-").replace(/^-+|-+$/g, "") || "entry"}.stithy.json`;

/** Downloads an entry as a file; `base` is the list it's in. */
export function ExportButton({ base, id, name }: { base: string; id: string; name: string }) {
  const save = async () => {
    const file = await api<unknown>(`${base}/${id}/export`);
    const url = URL.createObjectURL(new Blob([JSON.stringify(file, null, 2)], { type: "application/json" }));
    const a = document.createElement("a");

    a.href = url;
    a.download = fileName(name);
    a.click();
    URL.revokeObjectURL(url);
  };

  return (
    <Button variant="ghost" onClick={() => void save()} className="!min-h-8 max-sm:!min-h-10" title="Download it as a file">
      <Download size={14} aria-hidden="true" /> Export
    </Button>
  );
}

/** Reads a library file the user picks. */
export function ImportPicker<F extends { kind: string; name: string }>({ onFile, onError }: { onFile: (f: F) => void; onError: (msg: string) => void }) {
  const input = useRef<HTMLInputElement>(null);

  const read = async (f: File) => {
    try {
      const parsed: unknown = JSON.parse(await f.text());
      const fields = Object(parsed);

      if (!("stithy_team_library" in fields) || !("kind" in fields) || !("name" in fields)) {
        onError("This isn't a library file.");

        return;
      }
      // SAFETY: the fields that tell a library file are there; the server checks the rest on import.

      onFile(fields as F);
    } catch {
      onError("This file isn't JSON.");
    }
  };

  return (
    <>
      <input
        ref={input}
        type="file"
        accept=".json,application/json"
        className="hidden"
        aria-label="Library file"
        onChange={(e) => {
          const f = e.target.files?.[0];

          if (f) void read(f);
          e.target.value = "";
        }}
      />
      <Button onClick={() => input.current?.click()} className="!min-h-8 max-sm:!min-h-10">
        <Upload size={14} aria-hidden="true" /> Import a file
      </Button>
    </>
  );
}

/** What a card needs of an entry, whichever list it's in. */
export interface CardEntry {
  id: string;
  kind: string;
  name: string;
  description: string;
  columns: string[];
  can_edit: boolean;
}

/** An entry of the library in the marketplace: what it holds, exporting it, and for its owner renaming and removing it. */
export function EntryCard({
  entry,
  base,
  version,
  meta,
  removeText,
  children,
}: {
  entry: CardEntry;
  /** The list it's in: `/templates`, or the team library's. */
  base: string;
  version?: number;
  /** Below the description: who added it, say. */
  meta?: ReactNode;
  /** What removing asks. */
  removeText: string;
  /** Below the columns, e.g. whom it's shared with. */
  children?: ReactNode;
}) {
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(entry.name);
  const [description, setDescription] = useState(entry.description);
  const remove = useLibraryChange(() => api<null>(`${base}/${entry.id}`, { method: "DELETE" }));
  const rename = useLibraryChange((body: LibraryChange) => api<unknown>(`${base}/${entry.id}`, { method: "PUT", body }));

  return (
    <li aria-label={entry.name} className="flex flex-col gap-2 rounded-xl border border-line bg-panel p-4" data-kind={entry.kind}>
      <div className="flex flex-wrap items-start gap-2">
        <div className="min-w-0 flex-1 max-sm:basis-full">
          <p className="text-[15px] font-semibold text-fg">
            {entry.name} {version !== undefined && <span className="text-[13px] font-normal text-subtle">v{version}</span>}
          </p>
          {entry.description && <p className="text-[13px] leading-snug text-fg-2">{entry.description}</p>}
          {meta}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <ExportButton base={base} id={entry.id} name={entry.name} />
          {entry.can_edit && (
            <>
              <Button variant="ghost" onClick={() => setRenaming((v) => !v)} className="!min-h-8 max-sm:!min-h-10">
                Rename
              </Button>
              <Button
                variant="ghost"
                disabled={remove.isPending}
                onClick={async () => {
                  if (await ask({ title: removeText, text: "Workflows made from it keep their copy.", confirm: "Remove", danger: true })) remove.mutate(undefined);
                }}
                className="!min-h-8 max-sm:!min-h-10"
              >
                Remove
              </Button>
            </>
          )}
        </div>
      </div>
      <ColumnChips names={entry.columns} />
      {children}
      {renaming && (
        <form
          className="grid gap-3 sm:grid-cols-[1fr_1fr_auto] sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            rename.mutate({ name, description }, { onSuccess: () => setRenaming(false) });
          }}
        >
          <Label text="Name">
            <Input value={name} onChange={(e) => setName(e.target.value)} />
          </Label>
          <Label text="Description">
            <Input value={description} onChange={(e) => setDescription(e.target.value)} />
          </Label>
          <Button type="submit" disabled={!name.trim() || rename.isPending} className="!min-h-9">
            Save name
          </Button>
        </form>
      )}
      <ErrorText error={remove.error ?? rename.error} />
    </li>
  );
}

const taken = (e: Error | null) => e instanceof ApiError && e.status === 409;

/** Their library has an entry of this name already: replace it? */
const askReplace = (kind: string, name: string) =>
  ask({ title: `Your library already has a ${kind} named “${name.trim()}”.`, text: "Replace it with this one?", confirm: "Replace", danger: true });

const word = (kind: LibraryKind) => (kind === "block" ? "block" : "template");

/** Saves the draft, or some of its columns, to the user's own library. */
function SaveForm({ kind, ed }: { kind: LibraryKind; ed: WorkflowEditorApi }) {
  const block = kind === "block";
  const states = ed.draft.states;
  const [name, setName] = useState(block ? "" : ed.draft.name);
  const [description, setDescription] = useState("");
  const [first, setFirst] = useState(states[1]?.id ?? "");
  const [last, setLast] = useState(states[1]?.id ?? "");
  const [done, setDone] = useState<string | null>(null);
  const workflow = ed.draft;

  const check = useQuery({
    queryKey: ["templates", "check", first, last, JSON.stringify(workflow)],
    queryFn: () =>
      api<LibrarySaved>("/templates", {
        method: "POST",
        body: { kind, name: "check", workflow, first, last, dry_run: true } satisfies LibrarySave,
      }),
    enabled: block && !!first && !!last,
    retry: false,
  });

  const save = useLibraryChange((body: LibrarySave) => api<LibrarySaved>("/templates", { method: "POST", body }));

  const submit = (replace: boolean) => {
    setDone(null);
    save.mutate(
      { kind, name, description: description || undefined, workflow, first: block ? first : undefined, last: block ? last : undefined, replace },
      {
        onSuccess: () => {
          setDone(replace ? `Replaced ${name.trim()}.` : `Saved ${name.trim()}.`);
          setName("");
          setDescription("");
        },
        onError: async (e) => {
          // The name is theirs already: the new one takes its place, once they say so.
          if (!replace && taken(e) && (await askReplace(word(kind), name))) submit(true);
        },
      },
    );
  };

  const title = block ? "Save columns as a block" : "Save this workflow in the library";

  return (
    <form
      aria-label={title}
      className="flex flex-col gap-3 rounded-lg border border-dashed border-line-strong p-3"
      onSubmit={(e) => {
        e.preventDefault();
        submit(false);
      }}
    >
      <p className="text-[13px] font-semibold text-fg">{title}</p>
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
      {block && check.data && <IssueList issues={check.data.issues} draft={ed.draft} title="What stays in this workflow" />}
      <div className="grid gap-3 sm:grid-cols-2">
        <Label text="Name">
          <Input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
        </Label>
        <Label text="Description">
          <Input aria-label="Description" value={description} onChange={(e) => setDescription(e.target.value)} />
        </Label>
      </div>
      <ErrorText error={save.error} />
      <div className="flex flex-wrap items-center justify-end gap-2">
        {done && (
          <p role="status" className="mr-auto text-[12.5px] text-done">
            {done}
          </p>
        )}
        <Button type="submit" variant="primary" disabled={save.isPending || !name.trim() || (block && !!check.error)}>
          {block ? "Save block" : "Save workflow"}
        </Button>
      </div>
    </form>
  );
}

/** A file picked to import into the user's own library. */
function ImportForm({ file, onDone }: { file: LibraryFile; onDone: () => void }) {
  const [name, setName] = useState(file.name);
  const run = useLibraryChange((body: LibraryImport) => api<LibraryEntry>("/templates/import", { method: "POST", body }));

  const submit = (replace: boolean) =>
    run.mutate(
      { file, name, replace },
      {
        onSuccess: onDone,
        onError: async (e) => {
          if (!replace && taken(e) && (await askReplace(word(file.kind), name))) submit(true);
        },
      },
    );

  return (
    <form
      aria-label="Import a file"
      className="flex flex-col gap-3 rounded-lg border border-accent/40 bg-accent-soft/20 p-3"
      onSubmit={(e) => {
        e.preventDefault();
        submit(false);
      }}
    >
      <p className="text-[13px] font-semibold text-fg">
        Import the {word(file.kind)} “{file.name}”
      </p>
      {file.description && <p className="text-[12.5px] text-muted">{file.description}</p>}
      <Label text="Name">
        <Input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
      </Label>
      <ErrorText error={run.error} />
      <div className="flex justify-end gap-2">
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={run.isPending || !name.trim()}>
          Import
        </Button>
      </div>
    </form>
  );
}

/** A workflow or block the editor can start from or add: one's own, or one shared with one. */
export interface LibraryChoice {
  id: string;
  name: string;
  description: string;
  columns: string[];
  /** Where it's used from: `/templates/<id>/use` or the team library's. */
  base: string;
  shared: boolean;
}

/** The workflows or blocks New workflow and Add block offer: one's own, then those shared (the team library's where several sign in). */
export function useLibraryChoices(kind: LibraryKind, enabled: boolean): LibraryChoice[] {
  const team = useMultiUser();
  const own = useQuery({ ...ownLibraryQuery, enabled }).data ?? [];
  const shared = useQuery({ ...libraryQuery, enabled: enabled && team }).data ?? [];
  const choice = (base: string) => (e: CardEntry & { shared?: boolean }): LibraryChoice => ({ id: e.id, name: e.name, description: e.description, columns: e.columns, base, shared: base !== "/templates" || !!e.shared });

  return [
    ...own.filter((e) => e.kind === kind && (!team || !e.shared)).map(choice("/templates")),
    ...(team ? shared.filter((e) => e.kind === kind).map(choice("/team-library")) : []),
  ];
}

/** The marketplace's Workflows or Blocks: one's own, to rename, remove, export, share or import. */
export function YourLibrary({ kind, query }: { kind: LibraryKind; query: string }) {
  const library = useQuery(ownLibraryQuery);
  const team = useMultiUser();
  const [file, setFile] = useState<LibraryFile | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const all = (library.data ?? []).filter((e) => e.kind === kind);
  const matches = (e: LibraryEntry) => !query || `${e.name} ${e.description}`.toLowerCase().includes(query);
  const mine = all.filter((e) => !e.shared && matches(e));
  // Shared while others signed in, on a server of one person now: there to use, with no sharing of one's own.
  const left = team ? [] : all.filter((e) => e.shared && matches(e));
  const words = kind === "workflow" ? "workflows" : "blocks";

  return (
    <section aria-label="Your library" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-[15px] font-semibold">Your library</h2>
        {fileError && <p className="text-[12.5px] text-danger">{fileError}</p>}
        <ImportPicker<LibraryFile>
          onFile={(f) => {
            if (f.kind !== "workflow" && f.kind !== "block") {
              setFile(null);
              setFileError("This file holds neither a workflow nor a block.");

              return;
            }

            setFileError(null);
            setFile(f);
          }}
          onError={(message) => {
            setFile(null);
            setFileError(message);
          }}
        />
      </div>
      <ErrorText error={library.error} />
      {file && <ImportForm key={file.name} file={file} onDone={() => setFile(null)} />}
      {library.isSuccess && !mine.length && (
        <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-subtle">
          {query
            ? `None of your ${words} matches “${query}”.`
            : kind === "workflow"
              ? "No workflows of your own yet: in a workflow's editor, Save to library keeps one, for New workflow → Start from in any project."
              : "No blocks of your own yet: in a workflow's editor, Save to library keeps some columns (a review with your checklist, say) for Add block."}
        </p>
      )}
      {mine.length > 0 && (
        <ul aria-label={`Your ${words}`} className="grid gap-3 lg:grid-cols-2">
          {mine.map((e) => (
            <EntryCard key={e.id} entry={e} base="/templates" removeText={`Remove “${e.name}” from your library?`}>
              {team && <ShareEntry entry={e} />}
            </EntryCard>
          ))}
        </ul>
      )}
      {left.length > 0 && (
        <ul aria-label={`Shared ${words}`} className="grid gap-3 lg:grid-cols-2">
          {left.map((e) => (
            <EntryCard key={e.id} entry={e} base="/templates" removeText={`Remove “${e.name}” for everyone it's shared with?`} />
          ))}
        </ul>
      )}
    </section>
  );
}

/** Keeps the open workflow, or some of its columns, in the library: one's own, or (where several sign in) shared. */
export function SaveToLibraryDialog({ open, onClose, ed }: { open: boolean; onClose: () => void; ed: WorkflowEditorApi }) {
  const [kind, setKind] = useState<LibraryKind>("workflow");
  const [side, setSide] = useState<"mine" | "shared">("mine");
  const team = useMultiUser();
  const shared = useQuery({ ...libraryQuery, enabled: open && team });

  return (
    <Dialog open={open} onClose={onClose} title="Save to library" wide>
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center gap-3">
          <div role="tablist" aria-label="What to save" className="flex gap-1 self-start rounded-lg bg-surface-2 p-1">
            {(["workflow", "block"] as const).map((k) => (
              <button
                key={k}
                type="button"
                role="tab"
                aria-selected={kind === k}
                onClick={() => setKind(k)}
                className="rounded-md px-3 py-1.5 text-[13px] font-medium text-muted aria-selected:bg-panel aria-selected:text-fg max-sm:min-h-10"
              >
                {k === "workflow" ? "This workflow" : "Some columns"}
              </button>
            ))}
          </div>
          {team && (
            <div role="tablist" aria-label="Keep it for" className="flex gap-1 self-start rounded-lg bg-surface-2 p-1">
              {(["mine", "shared"] as const).map((s) => (
                <button
                  key={s}
                  type="button"
                  role="tab"
                  aria-selected={side === s}
                  onClick={() => setSide(s)}
                  className="rounded-md px-3 py-1.5 text-[13px] font-medium text-muted aria-selected:bg-panel aria-selected:text-fg max-sm:min-h-10"
                >
                  {s === "mine" ? "Only you" : "Shared"}
                </button>
              ))}
            </div>
          )}
        </div>
        {team && side === "shared" ? (
          <>
            <ErrorText error={shared.error} />
            {shared.isSuccess && <TeamSaveForm key={kind} kind={kind} ed={ed} entries={shared.data} />}
          </>
        ) : (
          <SaveForm key={kind} kind={kind} ed={ed} />
        )}
        <Link
          to="/marketplace/$category"
          params={{ category: kind === "workflow" ? "workflows" : "blocks" }}
          search={{ back: location.pathname + location.search, backLabel: "the workflow" }}
          className="flex items-center gap-2 self-start text-[13.5px] text-accent hover:underline"
        >
          <Store size={15} aria-hidden="true" />
          Your library and more {kind === "workflow" ? "workflows" : "blocks"} in the marketplace
        </Link>
      </div>
    </Dialog>
  );
}

/** The workflow editor's button to keep the workflow, or some of it, in the library. */
export function SaveToLibraryButton({ ed, className }: { ed: WorkflowEditorApi; className?: string }) {
  const [open, setOpen] = useState(false);

  return (
    <>
      <Button onClick={() => setOpen(true)} aria-label="Save to library" title="Keep this workflow, or some of its columns, in your library" className={clsx("shrink-0 !min-h-8 max-xl:!px-2.5 max-sm:!min-h-10", className)}>
        {/* Its icon alone below a wide screen: the editor's tools stay one row. */}
        <LibraryIcon size={14} aria-hidden="true" /> <span className="max-xl:hidden">Save to library</span>
      </Button>
      <SaveToLibraryDialog open={open} onClose={() => setOpen(false)} ed={ed} />
    </>
  );
}
