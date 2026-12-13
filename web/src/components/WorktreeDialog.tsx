import { useState, type FormEvent } from "react";

import type { ProjectView } from "../api";
import { useCreateWorktree } from "../queries";
import { Dialog } from "./Dialog";
import { Button, ErrorText, Field, Input } from "./ui";

export function WorktreeDialog({
  project,
  open,
  onClose,
  onCreated,
}: {
  project: ProjectView;
  open: boolean;
  onClose: () => void;
  /** The new worktree is the one shown next. */
  onCreated?: (id: string) => void;
}) {
  const projectId = project.id;
  const defaultBase = project.default_branch;
  const create = useCreateWorktree(projectId);
  const [name, setName] = useState("");
  const [branch, setBranch] = useState("");
  const [base, setBase] = useState("");

  const submit = (e: FormEvent) => {
    e.preventDefault();
    create.mutate(
      { name, branch: branch || undefined, base: base || undefined },
      {
        onSuccess: (wt) => {
          setName("");
          setBranch("");
          setBase("");
          onClose();
          onCreated?.(wt.id);
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title="New worktree">
      <form onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label="Name"
          htmlFor="wt-name"
          hint={`Created at ${project.bare ? project.path : `${project.path}/.stithy/worktrees`}/${slug(name) || "<name>"}. Also the branch name unless you set one.`}
        >
          <Input
            id="wt-name"
            required
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={project.bare ? "ws-03" : "api-9 oauth flow"}
          />
        </Field>
        <Field label="Branch (optional)" htmlFor="wt-branch" hint="An existing branch is checked out; a new one is created.">
          <Input id="wt-branch" value={branch} onChange={(e) => setBranch(e.target.value)} className="font-mono" />
        </Field>
        <Field label="Start from" htmlFor="wt-base">
          <Input id="wt-base" value={base} onChange={(e) => setBase(e.target.value)} placeholder={defaultBase} className="font-mono" />
        </Field>
        <ErrorText error={create.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={create.isPending || !name.trim()}>
            Create worktree
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** Mirrors the daemon's slugify, for the location preview. */
function slug(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
}
