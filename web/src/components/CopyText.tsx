import { useState } from "react";
import { Check, Copy } from "lucide-react";

import { copyText } from "../clipboard";

/** Text to copy into a form, selectable, with a button that copies it. */
export function CopyText({ text, label }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false);

  return (
    <span className="flex min-w-0 items-center gap-1 rounded-md border border-line bg-surface-2 py-1 pr-1 pl-2">
      {label && <span className="shrink-0 text-[12px] text-subtle">{label}</span>}
      <code className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg select-all">{text}</code>
      <button
        type="button"
        aria-label={`Copy ${text}`}
        onClick={() =>
          void copyText(text).then((ok) => {
            setCopied(ok);

            if (ok) setTimeout(() => setCopied(false), 1500);
          })
        }
        className="rounded p-1 text-muted hover:bg-surface hover:text-fg"
      >
        {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
      </button>
    </span>
  );
}
