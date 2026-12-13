import { useEffect, useRef, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Download, FileText, X } from "lucide-react";

import { isPicture, type TaskFile } from "../api";
import { taskFilesQuery, useAddTaskFiles, useDeleteTaskFile, useLabelTaskFile } from "../queries";
import { AttachButton, AttachmentList, fileSize, pastedFiles, useAttachments } from "./Attachments";
import { labels } from "../sensitivity";
import { ErrorText, Select } from "./ui";
import { ask } from "./Confirm";

const fileUrl = (taskId: string, file: TaskFile) => `/api/tasks/${taskId}/files/${file.id}`;

/** Which models may read the file: one a session's model may not read is held back from it. */
function FileLabel({ taskId, file }: { taskId: string; file: TaskFile }) {
  const set = useLabelTaskFile(taskId);

  return (
    <Select
      aria-label={`Label of ${file.name}`}
      title={labels.find((l) => l.label === file.label)?.hint}
      value={file.label}
      disabled={set.isPending}
      onChange={(e) => {
        const label = labels.find((l) => l.label === e.target.value)?.label;

        if (label) set.mutate({ fileId: file.id, label });
      }}
      className={clsx("!w-auto shrink-0 text-[12px]", file.label === "confidential" || file.label === "restricted" ? "text-[#f5d59a]" : "text-subtle")}
    >
      {labels.map((l) => (
        <option key={l.label} value={l.label}>
          {l.name}
        </option>
      ))}
    </Select>
  );
}

/**
 * The task (its heading and description, as children) with its files: pictures
 * as thumbnails, other files to download. Files are added with the plus by the
 * heading, by dropping them on the task or by pasting anywhere on the page. Without files there is no list and no hint: the
 * plus is enough.
 */
export function TaskFiles({ projectId, taskId, heading, children }: { projectId: string; taskId: string; heading: ReactNode; children: ReactNode }) {
  const files = useQuery(taskFilesQuery(taskId));
  const pending = useAttachments(projectId);
  const add = useAddTaskFiles();
  const remove = useDeleteTaskFile(taskId);

  // Finished uploads move onto the task.
  const moving = useRef(new Set<string>());
  useEffect(() => {
    for (const a of pending.items) {
      if (!a.upload || moving.current.has(a.key)) continue;
      moving.current.add(a.key);
      add.mutate({ taskId, uploads: [a.upload.id] }, { onSettled: () => pending.settle(a.key) });
    }
  }, [pending, add, taskId]);

  const { add: attach } = pending;
  useEffect(() => {
    // Anywhere on the page, in its text fields too (a file can't go into one);
    // not where a field attaches files of its own, or in a dialog.
    const paste = (e: ClipboardEvent) => {
      const target = e.target instanceof Element ? e.target : null;

      if (e.defaultPrevented || target?.closest("[role=dialog]")) return;
      const list = pastedFiles(e.clipboardData);

      if (list.length === 0) return;
      e.preventDefault();
      attach(list);
    };

    document.addEventListener("paste", paste);

    return () => document.removeEventListener("paste", paste);
  }, [attach]);

  const list = files.data ?? [];
  const pictures = list.filter((f) => isPicture(f.media_type));
  const others = list.filter((f) => !isPicture(f.media_type));

  const removeFile = async (f: TaskFile) => {
    if (await ask({ title: `Remove ${f.name} from the task?`, confirm: "Remove", danger: true })) remove.mutate(f.id);
  };

  return (
    <section
      aria-label="The task"
      {...pending.dropProps}
      // Padded for the drop area, pulled out so its text lines up with the sections around it.
      className={clsx("-m-3 flex flex-col gap-2 rounded-lg border border-dashed p-3", pending.dragging ? "border-accent" : "border-transparent")}
    >
      <div className="flex items-center gap-1">
        {heading}
        <AttachButton onFiles={pending.add} disabled={pending.full} below />
      </div>
      {children}
      <ErrorText error={files.error ?? add.error ?? remove.error} />
      {(list.length > 0 || pending.items.length > 0) && (
      <section aria-label="Attachments">
        <h3 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle uppercase">
          Attachments{list.length > 0 && <span className="ml-1.5 font-normal">{list.length}</span>}
        </h3>
      {list.some((f) => f.label === "confidential" || f.label === "restricted") && (
        <p className="mt-1 text-[12px] text-subtle">
          An agent gets a file only if its model may read the file's label: models in the cloud don't get Confidential or Restricted ones (Settings → Agents → Models).
        </p>
      )}
      {pictures.length > 0 && (
        <ul aria-label="Pictures" className="mt-2 flex flex-wrap gap-2">
          {pictures.map((f) => (
            <li key={f.id} className="group relative">
              <a href={fileUrl(taskId, f)} target="_blank" rel="noreferrer" className="block overflow-hidden rounded-lg border border-line-strong">
                <img src={fileUrl(taskId, f)} alt={f.name} loading="lazy" className="h-28 max-w-56 object-cover max-sm:h-24" />
              </a>
              <div className="mt-1">
                <FileLabel taskId={taskId} file={f} />
              </div>
              <button
                type="button"
                onClick={() => removeFile(f)}
                aria-label={`Remove ${f.name}`}
                className="absolute top-1 right-1 flex size-7 items-center justify-center rounded-md bg-bg/80 text-muted opacity-0 group-hover:opacity-100 hover:text-fg focus-visible:opacity-100 max-md:opacity-100"
              >
                <X size={14} aria-hidden="true" />
              </button>
            </li>
          ))}
        </ul>
      )}
      {others.length > 0 && (
        <ul aria-label="Files" className="mt-2 flex flex-col gap-1">
          {others.map((f) => (
            <li key={f.id} className="flex min-h-9 items-center gap-2 rounded-md px-1 hover:bg-surface-2">
              <FileText size={15} className="shrink-0 text-muted" aria-hidden="true" />
              <a href={fileUrl(taskId, f)} download={f.name} className="min-w-0 flex-1 truncate text-fg-2 hover:text-fg">
                {f.name}
              </a>
              <span className="shrink-0 text-[12px] text-subtle max-sm:hidden">{fileSize(f.size)}</span>
              <FileLabel taskId={taskId} file={f} />
              <a href={fileUrl(taskId, f)} download={f.name} aria-label={`Download ${f.name}`} className="flex size-8 items-center justify-center rounded text-muted hover:text-fg">
                <Download size={14} aria-hidden="true" />
              </a>
              <button
                type="button"
                onClick={() => removeFile(f)}
                aria-label={`Remove ${f.name}`}
                className="flex size-8 items-center justify-center rounded text-muted hover:text-fg"
              >
                <X size={14} aria-hidden="true" />
              </button>
            </li>
          ))}
        </ul>
      )}
      <AttachmentList items={pending.items} onRemove={pending.remove} className="mt-2" />
      </section>
      )}
    </section>
  );
}
