import type { ClipboardEvent } from "react";
import { Eye, Pencil } from "lucide-react";

import { Markdown } from "./Markdown";

/**
 * A chat box's text: typed, or shown as the Markdown the agent will get.
 * Enter sends, Shift+Enter starts a new line.
 */
export function PromptField({
  id,
  value,
  onChange,
  onPaste,
  placeholder,
  preview,
}: {
  id: string;
  value: string;
  onChange: (text: string) => void;
  onPaste?: (e: ClipboardEvent<HTMLTextAreaElement>) => void;
  placeholder: string;
  preview: boolean;
}) {
  if (preview)
    return (
      <div id={id} role="region" aria-label="Preview" className="max-h-60 min-h-9 min-w-0 flex-1 overflow-auto py-2 text-fg">
        <Markdown className="[&_p]:whitespace-pre-wrap">{value}</Markdown>
      </div>
    );

  return (
    <textarea
      id={id}
      rows={1}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      onPaste={onPaste}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
          e.preventDefault();
          e.currentTarget.form?.requestSubmit();
        }
      }}
      placeholder={placeholder}
      className="max-h-40 min-h-9 flex-1 resize-none bg-transparent py-2 text-fg outline-none placeholder:truncate placeholder:text-subtle"
    />
  );
}

/** Switches a chat box between writing and its Markdown preview. */
export function PreviewToggle({ on, onToggle, disabled }: { on: boolean; onToggle: () => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      aria-pressed={on}
      aria-label={on ? "Back to writing" : "Preview"}
      title={on ? "Write" : "Preview the Markdown"}
      onClick={onToggle}
      disabled={disabled}
      className="flex size-9 shrink-0 items-center justify-center rounded-lg text-subtle hover:bg-surface-2 hover:text-fg disabled:opacity-30 max-sm:size-11"
    >
      {on ? <Pencil size={15} aria-hidden="true" /> : <Eye size={16} aria-hidden="true" />}
    </button>
  );
}
