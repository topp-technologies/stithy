import { useCallback, useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type RefObject } from "react";
import clsx from "clsx";
import { AlertTriangle, Camera, FileText, Images, LoaderCircle, Paperclip, Plus, X } from "lucide-react";

import { api, uploadFile, type Upload } from "../api";

/** Files per prompt (the daemon's limit). */
const MAX_FILES = 10;

/** The largest file (the daemon's limit). */
const MAX_BYTES = 20 * 1024 * 1024;

/** A file being attached: uploading, uploaded or failed. */
export interface Attached {
  key: string;
  name: string;
  /** For images, a local preview. */
  preview?: string;
  progress: number;
  upload?: Upload;
  error?: string;
  abort: AbortController;
}

let nextKey = 0;

/**
 * Files attached to a prompt. Each is uploaded right away; `ids` are the
 * finished uploads to send with the prompt. Uploads left unsent are removed
 * when the composer goes away.
 */
/**
 * The files a paste brings: copied files, screenshots, a picture copied from a
 * page (some browsers give those only as items). None when it brings text as
 * well (a spreadsheet's cells come with a picture of them): the text goes in.
 */
export function pastedFiles(data: DataTransfer | null): File[] {
  if (!data || data.types.includes("text/plain")) return [];
  const files = [...data.files];

  if (files.length > 0) return files;

  return [...data.items].flatMap((i) => {
    const f = i.kind === "file" ? i.getAsFile() : null;

    return f ? [f] : [];
  });
}

export function useAttachments(projectId: string) {
  const [items, setItems] = useState<Attached[]>([]);
  const current = useRef(items);
  current.current = items;

  const update = (key: string, change: Partial<Attached>) =>
    setItems((list) => list.map((a) => (a.key === key ? { ...a, ...change } : a)));

  const add = useCallback(
    (files: Iterable<File>) => {
      const room = MAX_FILES - current.current.length;

      const added: Attached[] = [...files].slice(0, Math.max(0, room)).map((file) => ({
        key: `a${nextKey++}`,
        name: file.name || "Pasted image",
        preview: file.type.startsWith("image/") ? URL.createObjectURL(file) : undefined,
        progress: 0,
        abort: new AbortController(),
        error: file.size > MAX_BYTES ? "Larger than 20 MB" : undefined,
      }));

      setItems((list) => [...list, ...added]);
      [...files].slice(0, added.length).forEach((file, i) => {
        const a = added[i]!;

        if (a.error) return;
        uploadFile(projectId, file, (progress) => update(a.key, { progress }), a.abort.signal).then(
          (upload) => update(a.key, { upload, progress: 1 }),
          (e: Error) => e.name !== "AbortError" && update(a.key, { error: e.message }),
        );
      });
    },
    [projectId],
  );

  const forget = (a: Attached, unsent: boolean) => {
    a.abort.abort();

    if (a.preview) URL.revokeObjectURL(a.preview);

    if (unsent && a.upload) void api(`/uploads/${a.upload.id}`, { method: "DELETE" }).catch(() => {});
  };

  const remove = (key: string) => {
    const a = current.current.find((x) => x.key === key);

    if (a) forget(a, true);
    setItems((list) => list.filter((x) => x.key !== key));
  };

  /** One upload was used (e.g. moved onto a task): forget it, keep it on the server. */
  const settle = (key: string) => {
    const a = current.current.find((x) => x.key === key);

    if (a) forget(a, false);
    setItems((list) => list.filter((x) => x.key !== key));
  };

  /** After sending: the uploads are gone on the server already. */
  const clear = () => {
    current.current.forEach((a) => forget(a, false));
    setItems([]);
  };

  useEffect(() => () => current.current.forEach((a) => forget(a, true)), []);

  /** Pasted files (screenshots, copied pictures and files) are attached. */
  const onPaste = (e: ClipboardEvent) => {
    const files = pastedFiles(e.clipboardData);

    if (files.length === 0) return;
    e.preventDefault();
    add(files);
  };

  const [dragging, setDragging] = useState(false);

  const dropProps = {
    onDragOver: (e: DragEvent) => {
      if (![...e.dataTransfer.types].includes("Files")) return;
      e.preventDefault();
      setDragging(true);
    },
    onDragLeave: () => setDragging(false),
    onDrop: (e: DragEvent) => {
      setDragging(false);

      if (e.dataTransfer.files.length === 0) return;
      e.preventDefault();
      add(e.dataTransfer.files);
    },
  };

  return {
    items,
    add,
    remove,
    settle,
    clear,
    onPaste,
    dropProps,
    dragging,
    ids: items.flatMap((a) => (a.upload ? [a.upload.id] : [])),
    /** Still uploading, or failed: not ready to send. */
    blocked: items.some((a) => !a.upload),
    full: items.length >= MAX_FILES,
  };
}

/** Phones and tablets get a menu with the camera; mice open the file picker. */
const coarse = () => typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches;

/** The plus button: files on desktop; camera, photos or files on phones. */
export function AttachButton({
  onFiles,
  disabled,
  className,
  labelled,
  below,
}: {
  onFiles: (files: File[]) => void;
  /** The menu opens below the button (one near the top of the page), not above it. */
  below?: boolean;
  disabled?: boolean;
  className?: string;
  /** Says "Attach files" next to the "+" (in a form, where a bare "+" says little). */
  labelled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const photos = useRef<HTMLInputElement>(null);
  const any = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus();
    const away = (e: PointerEvent) => !(e.target instanceof Node && root.current?.contains(e.target)) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);

    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  const input = (ref: RefObject<HTMLInputElement | null>, props: { accept?: string; capture?: "environment"; label: string }) => (
    <input
      ref={ref}
      type="file"
      multiple={!props.capture}
      accept={props.accept}
      capture={props.capture}
      aria-label={props.label}
      className="hidden"
      onChange={(e) => {
        const files = [...(e.target.files ?? [])];
        e.target.value = "";

        if (files.length) onFiles(files);
      }}
    />
  );

  const pick = (ref: RefObject<HTMLInputElement | null>) => () => {
    setOpen(false);
    ref.current?.click();
  };

  const item =
    "flex min-h-11 w-full items-center gap-2.5 rounded-md px-2.5 text-left text-[14px] text-fg-2 outline-none hover:bg-surface-2 focus-visible:bg-surface-2";

  return (
    <div ref={root} className={clsx("relative shrink-0", className)}>
      <button
        type="button"
        aria-label="Attach files"
        title="Attach files (or paste, or drop them here)"
        aria-haspopup={coarse() ? "menu" : undefined}
        aria-expanded={coarse() ? open : undefined}
        disabled={disabled}
        onClick={() => (coarse() ? setOpen((v) => !v) : any.current?.click())}
        className={clsx(
          "flex items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg disabled:opacity-50",
          labelled ? "h-9 gap-1.5 px-2 text-[13px] max-sm:h-11" : "size-9 max-sm:size-11",
        )}
      >
        <Plus size={18} aria-hidden="true" />
        {labelled && <span aria-hidden="true">Attach files</span>}
      </button>
      {input(camera, { accept: "image/*", capture: "environment", label: "Take a photo" })}
      {input(photos, { accept: "image/*", label: "Choose photos" })}
      {input(any, { label: "Choose files" })}
      {open && (
        <div
          role="menu"
          aria-label="Attach"
          className={clsx("absolute left-0 z-40 flex w-52", below ? "top-full mt-1" : "bottom-full mb-1", "flex-col rounded-lg border border-line-strong bg-panel p-1 shadow-xl")}
        >
          <button type="button" role="menuitem" onClick={pick(camera)} className={item}>
            <Camera size={16} aria-hidden="true" /> Camera
          </button>
          <button type="button" role="menuitem" onClick={pick(photos)} className={item}>
            <Images size={16} aria-hidden="true" /> Photos
          </button>
          <button type="button" role="menuitem" onClick={pick(any)} className={item}>
            <Paperclip size={16} aria-hidden="true" /> File
          </button>
        </div>
      )}
    </div>
  );
}

/** The attached files as chips: a thumbnail or file icon, progress, remove. */
export function AttachmentList({ items, onRemove, className }: { items: Attached[]; onRemove: (key: string) => void; className?: string }) {
  if (items.length === 0) return null;

  return (
    <ul aria-label="Attachments" className={clsx("flex flex-wrap gap-2", className)}>
      {items.map((a) => (
        <li
          key={a.key}
          title={a.error ?? a.name}
          className={clsx(
            "relative flex h-14 max-w-56 items-center gap-2 overflow-hidden rounded-lg border bg-surface-2 pr-8 text-[12px]",
            a.error ? "border-[#5a2a2a]" : "border-line-strong",
            a.preview ? "pl-0" : "pl-2.5",
          )}
        >
          {a.preview ? (
            <img src={a.preview} alt="" className="h-full w-14 shrink-0 object-cover" />
          ) : (
            <FileText size={18} className="shrink-0 text-muted" aria-hidden="true" />
          )}
          <span className="flex min-w-0 flex-col">
            <span className="truncate text-fg-2">{a.name}</span>
            {a.error ? (
              <span className="flex items-center gap-1 text-[#f2a7a7]">
                <AlertTriangle size={12} aria-hidden="true" /> {a.error}
              </span>
            ) : a.upload ? (
              <span className="text-subtle">{fileSize(a.upload.size)}</span>
            ) : (
              <span className="flex items-center gap-1 text-subtle">
                <LoaderCircle size={12} className="animate-spin" aria-hidden="true" /> Uploading… {Math.round(a.progress * 100)}%
              </span>
            )}
          </span>
          <button
            type="button"
            onClick={() => onRemove(a.key)}
            aria-label={`Remove ${a.name}`}
            className="absolute top-1 right-1 flex size-6 items-center justify-center rounded text-muted hover:bg-surface hover:text-fg max-sm:size-8"
          >
            <X size={14} aria-hidden="true" />
          </button>
        </li>
      ))}
    </ul>
  );
}

export function fileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;

  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;

  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
