import { useState, type SyntheticEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouterState } from "@tanstack/react-router";

import { api } from "@/api";
import { BackButton } from "@/components/BackButton";
import { Button, ErrorText, Field, Input, PageHeader, Textarea } from "@/components/ui";
import { defined, text, type RawFields } from "@/parse";
import type { TeamEntry } from "@/gen/TeamEntry";
import type { TeamItemAdded } from "@/gen/TeamItemAdded";
import type { TeamItemCategory } from "@/gen/TeamItemCategory";
import type { TeamItemSave } from "@/gen/TeamItemSave";
import { libraryQuery } from "./TeamLibrary";

// A plugin's items in the team library (automations): a plugin's page links
// here with its category to add one of them (to `project`, for a category
// whose items go into one), or (`save`, the id of one of its things) to save
// one to the library. `back` is the page that linked here.

export const itemLibrarySearch = (search: RawFields) => defined({ category: text(search.category), project: text(search.project), save: text(search.save), back: text(search.back) });

const categoryQuery = (name: string) => ({ queryKey: ["team-library", "category", name], queryFn: () => api<TeamItemCategory>(`/team-library/category?name=${encodeURIComponent(name)}`), enabled: name !== "" });

export function ItemLibraryPage() {
  const search = new URLSearchParams(useRouterState({ select: (s) => s.location.searchStr }));
  const category = search.get("category") ?? "";
  const project = search.get("project") ?? undefined;
  const save = search.get("save") ?? undefined;
  const backTo = search.get("back");
  const navigate = useNavigate();
  const spec = useQuery(categoryQuery(category));
  const label = spec.data?.spec.label ?? "Items";
  // Back to the page whose line led here.
  const back = () => void navigate({ href: backTo?.startsWith("/") ? backTo : "/" });

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title={save ? "Save to team library" : `${label} in the team library`} leading={<BackButton up={back} />} />
      <div className="mx-auto flex w-full max-w-2xl flex-col gap-3 p-4 sm:p-6">
        <ErrorText error={spec.error} />
        {spec.data && (save ? <SaveForm category={category} spec={spec.data} id={save} onDone={back} /> : <AddList category={category} spec={spec.data} project={project} />)}
      </div>
    </div>
  );
}

/** The library's items of the category, each added with Add. */
function AddList({ category, spec, project }: { category: string; spec: TeamItemCategory; project?: string }) {
  const library = useQuery(libraryQuery);
  const navigate = useNavigate();
  const entries = library.data?.filter((e) => e.kind === "item" && e.category === category) ?? [];
  const label = spec.spec.label;

  const add = useMutation({
    mutationFn: (entry: TeamEntry) => api<TeamItemAdded>(`/team-library/${entry.id}/add-item`, { method: "POST", body: { project } }),
    onSuccess: (added) => {
      if (added.link) void navigate({ href: added.link });
    },
  });

  return (
    <>
      <ErrorText error={library.error ?? add.error} />
      {library.isSuccess && entries.length === 0 && <p className="text-[13px] text-subtle">None yet. Save one to it from {spec.plugin}, and those you share it with can add it.</p>}
      <ul aria-label={`${label} in the team library`} className="flex flex-col divide-y divide-line rounded-lg border border-line bg-surface">
        {entries.map((e) => (
          <li key={e.id} className="flex flex-wrap items-center gap-2 px-3 py-2.5">
            <div className="min-w-0 flex-1 basis-56">
              <p className="font-medium">
                {e.name} <span className="text-[12px] font-normal text-subtle">v{e.version} · {e.author}</span>
              </p>
              {e.summary && <p className="text-[12.5px] text-fg-2">{e.summary}</p>}
              {e.description && <p className="text-[12px] text-subtle">{e.description}</p>}
            </div>
            {(project || !spec.spec.project) && (
              <Button onClick={() => add.mutate(e)} disabled={add.isPending} aria-label={`Add ${e.name}`}>
                Add
              </Button>
            )}
          </li>
        ))}
      </ul>
      {spec.spec.shared && <p className="text-[12px] text-subtle">{spec.spec.shared}</p>}
    </>
  );
}

/** Saves one of the plugin's things to the team library, new or as the next version of its entry. */
function SaveForm({ category, spec, id, onDone }: { category: string; spec: TeamItemCategory; id: string; onDone: () => void }) {
  const library = useQuery(libraryQuery);
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const existing = name.trim() ? library.data?.find((e) => e.kind === "item" && e.category === category && e.can_edit && e.name === name.trim()) : undefined;
  // Saved: said so, until they go back.
  const [saved, setSaved] = useState<TeamEntry | null>(null);

  const save = useMutation({
    mutationFn: (body: TeamItemSave) => api<TeamEntry>("/team-library/items", { method: "POST", body }),
    onSuccess: (entry) => {
      void qc.invalidateQueries({ queryKey: ["team-library"] });
      setSaved(entry);
    },
  });

  const submit = (e: SyntheticEvent) => {
    e.preventDefault();
    save.mutate({ category, id, name: name.trim() || undefined, description: description || undefined, entry: existing?.id });
  };

  if (saved) {
    return (
      <div className="flex flex-col gap-4">
        <p role="status" className="text-[13.5px] text-fg-2">
          Saved “{saved.name}” to the team library. Others add it from {spec.plugin}, with Team library.
        </p>
        <Button variant="primary" className="self-end" onClick={onDone}>
          Done
        </Button>
      </div>
    );
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <Field label="Name in the library" htmlFor="library-item-name" hint="Empty: its own.">
        <Input id="library-item-name" value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      <Field label="Description (optional)" htmlFor="library-item-description">
        <Textarea id="library-item-description" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} />
      </Field>
      <p className="text-[12px] text-subtle">
        {spec.spec.shared}
        {existing && ` It becomes version ${existing.version + 1} of “${existing.name}”.`}
      </p>
      <ErrorText error={save.error} />
      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" onClick={onDone}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" disabled={save.isPending}>
          {existing ? "Save new version" : "Save"}
        </Button>
      </div>
    </form>
  );
}
