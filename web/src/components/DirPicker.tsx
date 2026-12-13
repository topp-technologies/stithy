import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft, Folder, GitBranch } from "lucide-react";

import { dirsQuery } from "../queries";
import { Button, ErrorText } from "./ui";

/** Browses server directories and picks a git repository. */
export function DirPicker({ onPick, pending }: { onPick: (path: string) => void; pending?: boolean }) {
  const [path, setPath] = useState<string | null>(null);
  const dirs = useQuery(dirsQuery(path));
  const listing = dirs.data;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <Button
          variant="ghost"
          aria-label="Parent folder"
          disabled={!listing?.parent}
          onClick={() => listing?.parent && setPath(listing.parent)}
          className="px-2"
        >
          <ChevronLeft size={16} aria-hidden="true" />
        </Button>
        <p className="min-w-0 flex-1 truncate font-mono text-[12px] text-muted" title={listing?.path}>
          {listing?.path ?? "…"}
        </p>
      </div>
      <ErrorText error={dirs.error} />
      <ul className="max-h-[50vh] overflow-auto rounded-lg border border-line bg-surface">
        {listing?.entries.length === 0 && <li className="px-3 py-6 text-center text-subtle">No folders here.</li>}
        {listing?.entries.map((entry) => (
          <li key={entry.path} className="flex items-center border-b border-line last:border-0">
            <button
              type="button"
              onClick={() => setPath(entry.path)}
              className="flex min-h-11 min-w-0 flex-1 items-center gap-2.5 px-3 text-left text-fg-2 hover:bg-surface-2"
            >
              {entry.is_repo ? (
                <GitBranch size={16} className="shrink-0 text-accent" aria-hidden="true" />
              ) : (
                <Folder size={16} className="shrink-0 text-subtle" aria-hidden="true" />
              )}
              <span className="truncate">{entry.name}</span>
            </button>
            {entry.is_repo && (
              <Button variant="primary" className="mr-2" disabled={pending} onClick={() => onPick(entry.path)}>
                Add
              </Button>
            )}
          </li>
        ))}
      </ul>
      {listing && (
        <div className="flex items-center justify-between gap-3">
          <p className="text-[12px] text-subtle">
            Repositories are marked with a branch icon. Folders that are already projects are not shown.
          </p>
          {listing.can_add && (
            <Button disabled={pending} onClick={() => onPick(listing.path)}>
              Add this folder
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
