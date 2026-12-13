import type { ReactNode } from "react";

/** The frame's toolbar: the page around it names the page, so a part's own title (an automation's) and its buttons. */
export function Bar({ title, leading, children }: { title?: ReactNode; leading?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex min-h-13 flex-wrap items-center gap-2 border-b border-line py-2 pr-4 pl-3 sm:pr-5 sm:pl-5">
      {leading}
      {title ? <h2 className="mr-auto text-[15px] font-semibold">{title}</h2> : <span className="mr-auto" />}
      {children}
    </header>
  );
}
