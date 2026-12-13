import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, FileText, Image as ImageIcon, Paperclip, Trash2 } from "lucide-react";
import clsx from "clsx";

import type { OutputKind, StoryEntry, TaskOutput } from "../../api";
import { ConfirmDelete } from "../../components/ConfirmDelete";
import { documentName } from "../../documentName";
import { ErrorText } from "../../components/ui";
import { outputTextQuery, outputUrl, taskOutputsQuery, useDeleteOutput } from "../../queries";
import { useActorName } from "../../models";
import { entryTime } from "./Story";

type Kind = OutputKind | "document" | "all";

const kinds: { id: Kind; label: string }[] = [
  { id: "all", label: "All" },
  { id: "document", label: "Documents" },
  { id: "log", label: "Logs" },
  { id: "image", label: "Pictures" },
  { id: "file", label: "Files" },
];

/** "12 KB", "1.4 MB". */
export function size(bytes: number | bigint): string {
  const n = Number(bytes);

  if (n < 1024) return `${n} B`;

  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;

  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

const icon = (kind: OutputKind) =>
  kind === "image" ? <ImageIcon size={14} aria-hidden="true" /> : kind === "log" ? <FileText size={14} aria-hidden="true" /> : <Paperclip size={14} aria-hidden="true" />;

/** A log line's colour: passes green, failures red. */
function lineTone(line: string): string | undefined {
  if (/(✖|✗|\bFAIL(ED|URE)?\b|\bERROR\b|panicked|^error)/.test(line)) return "text-danger";

  if (/(✔|✓|\bPASS(ED)?\b|\bok\b)/.test(line)) return "text-done";

  return undefined;
}

/** A file that is text worth reading here (data, config, notes), not too long. */
function readable(output: TaskOutput): boolean {
  const ext = output.file_name.split(".").pop()?.toLowerCase() ?? "";

  return output.size <= 512 * 1024 && ["json", "csv", "tsv", "txt", "md", "yaml", "yml", "toml", "xml", "html", "diff", "patch"].includes(ext);
}

function LogView({ taskId, output }: { taskId: string; output: TaskOutput }) {
  const text = useQuery(outputTextQuery(taskId, output.id));

  if (text.error) return <ErrorText error={text.error} />;

  if (text.data === undefined) return <p className="text-subtle">Loading…</p>;

  return (
    <pre
      aria-label={`${output.name} v${output.version}`}
      className="max-h-[70vh] overflow-auto rounded-lg border border-line bg-[#14110d] p-3 font-mono text-[12px] leading-relaxed max-sm:break-words max-sm:whitespace-pre-wrap"
    >
      {text.data.split("\n").map((line, i) => (
        <div key={i} className={lineTone(line)}>
          {line || " "}
        </div>
      ))}
    </pre>
  );
}

/** One version of an output, as its kind shows: a log's text, a picture, a file to download. */
export function OutputView({ taskId, outputId, onDeleted }: { taskId: string; outputId: string; onDeleted: () => void }) {
  const outputs = useQuery(taskOutputsQuery(taskId));
  const remove = useDeleteOutput(taskId);
  const [deleting, setDeleting] = useState(false);
  const output = outputs.data?.find((o) => o.id === outputId);

  if (outputs.error) return <ErrorText error={outputs.error} />;

  if (!output) return <p className="text-subtle">{outputs.isPending ? "Loading…" : "This output is gone."}</p>;
  const url = outputUrl(taskId, output.id);

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2 text-[12.5px] text-muted">
        <span className="font-mono text-fg-2">{output.file_name}</span>
        <span>· {size(output.size)}</span>
        <a href={url} download={output.file_name} className="ml-auto inline-flex items-center gap-1 text-accent hover:underline">
          <Download size={13} aria-hidden="true" /> Download
        </a>
        <button
          type="button"
          onClick={() => {
            remove.reset();
            setDeleting(true);
          }}
          className="inline-flex min-h-8 items-center gap-1 rounded px-1.5 text-muted hover:text-danger"
        >
          <Trash2 size={13} aria-hidden="true" /> Delete
        </button>
      </div>
      <ConfirmDelete
        open={deleting}
        title={`Delete ${output.name} v${output.version}?`}
        goes={[`this version of ${output.name}, and its step in the timeline`]}
        stays={output.version > 1 ? "Its other versions stay." : undefined}
        confirm="Delete"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate(output.id, { onSuccess: onDeleted })}
        onClose={() => setDeleting(false)}
      />
      {output.kind === "image" ? (
        <a href={url} target="_blank" rel="noreferrer" className="self-start">
          <img src={url} alt={output.name} className="max-h-[70vh] max-w-full rounded-lg border border-line" />
        </a>
      ) : output.kind === "log" || readable(output) ? (
        <LogView taskId={taskId} output={output} />
      ) : (
        <p className="text-subtle">A file to download; it isn't shown here.</p>
      )}
    </div>
  );
}

/**
 * Everything written or attached on the task: the newest version of each
 * document and output, newest first, by kind. Choosing one opens it in the timeline.
 */
export function Outputs({
  projectId,
  taskId,
  entries,
  onSelect,
}: {
  projectId: string;
  taskId: string;
  /** The story, for the documents' versions. */
  entries: StoryEntry[];
  onSelect: (entryId: string) => void;
}) {
  const outputs = useQuery(taskOutputsQuery(taskId));
  const actor = useActorName(projectId);
  const [kind, setKind] = useState<Kind>("all");
  const latest = new Map<string, TaskOutput>();

  for (const o of outputs.data ?? []) latest.set(o.name, o);
  const docs = new Map<string, StoryEntry>();

  for (const e of entries) if (e.kind === "document" && e.refs.document) docs.set(e.refs.document, e);
  const shown = [...latest.values()].reverse().filter((o) => kind === "all" || o.kind === kind);
  const shownDocs = kind === "all" || kind === "document" ? [...docs.values()].reverse() : [];

  return (
    <div className="flex flex-col gap-3">
      <div role="group" aria-label="Kind" className="flex flex-wrap gap-1">
        {kinds.map((k) => (
          <button
            key={k.id}
            type="button"
            aria-pressed={kind === k.id}
            onClick={() => setKind(k.id)}
            className={clsx(
              "min-h-8 rounded-md px-2.5 text-[12.5px] max-sm:min-h-10",
              kind === k.id ? "bg-surface-2 text-fg" : "text-subtle hover:text-fg",
            )}
          >
            {k.label}
          </button>
        ))}
      </div>
      <ErrorText error={outputs.error} />
      {outputs.data && shown.length + shownDocs.length === 0 && (
        <p className="text-subtle">
          {latest.size + docs.size === 0
            ? "Nothing yet. Agents write documents such as the plan, and attach test logs, screenshots and files."
            : "None of this kind."}
        </p>
      )}
      <ul aria-label="Outputs" className="grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-2.5">
        {shownDocs.map((e) => (
          <li key={e.id}>
            <button
              type="button"
              onClick={() => onSelect(e.id)}
              className="flex w-full flex-col gap-1 rounded-xl border border-line bg-surface p-3 text-left hover:border-line-strong"
            >
              {/* Under "Documents" the kind is said already. */}
              {(kind === "all" || (e.refs.version ?? 1) > 1) && (
                <span className="flex items-center gap-1.5 font-mono text-[11px] tracking-[0.06em] text-subtle uppercase">
                  {kind === "all" && (
                    <>
                      <FileText size={14} aria-hidden="true" /> Document
                    </>
                  )}
                  {(e.refs.version ?? 1) > 1 && <span className="normal-case">{kind === "all" && "· "}v{e.refs.version}</span>}
                </span>
              )}
              <span className="font-medium text-fg">{documentName(e.refs.document!)}</span>
              <span className="text-[12px] text-subtle">
                {actor(e.actor)} · {entryTime(e.at)}
              </span>
            </button>
          </li>
        ))}
        {shown.map((o) => (
          <li key={o.id}>
            <button
              type="button"
              // A command's log opens with its run.
              onClick={() => onSelect(entries.find((e) => e.refs.output === o.id)?.id ?? `o:${o.id}`)}
              className="flex w-full flex-col gap-1.5 overflow-hidden rounded-xl border border-line bg-surface text-left hover:border-line-strong"
            >
              {o.kind === "image" && (
                <img src={outputUrl(taskId, o.id)} alt="" loading="lazy" className="h-32 w-full border-b border-line object-cover" />
              )}
              <span className="flex flex-col gap-1 p-3 pt-1.5">
                {(kind === "all" || o.version > 1) && (
                  <span className="flex items-center gap-1.5 font-mono text-[11px] tracking-[0.06em] text-subtle uppercase">
                    {kind === "all" && (
                      <>
                        {icon(o.kind)} {o.kind === "image" ? "Picture" : o.kind}
                      </>
                    )}
                    {o.version > 1 && <span className="normal-case">{kind === "all" && "· "}v{o.version}</span>}
                  </span>
                )}
                <span className="font-medium text-fg">{o.name}</span>
                <span className="text-[12px] text-subtle">
                  {actor(o.author)} · {entryTime(o.created_at)} · {size(o.size)}
                </span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
