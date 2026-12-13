import type { ReactNode } from "react";

import { DOCS_URL } from "../system";

/** A settings section's one line of what it is, a link to the docs for the rest, and its "New …" button on the right. */
export function SettingsIntro({ children, docs, action }: { children: ReactNode; docs: string; action?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
      <p className="min-w-0 flex-1 basis-56 text-[12px] text-subtle">
        {children}{" "}
        <a href={`${DOCS_URL}/${docs}`} target="_blank" rel="noreferrer" className="text-muted underline decoration-line-strong underline-offset-2 hover:text-fg">
          More in the docs
        </a>
      </p>
      {action}
    </div>
  );
}
