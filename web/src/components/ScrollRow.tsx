import clsx from "clsx";
import type { ReactNode } from "react";

import { useScrollFade } from "../scrollFade";

/** A row of tabs or steps that scrolls sideways on narrow screens, with faded edges while more is off-screen. */
export function ScrollRow({ current, className, children, ...rest }: { current: string | null; className?: string; children: ReactNode; role?: string; "aria-label"?: string }) {
  const row = useScrollFade<HTMLDivElement>(current);

  return (
    <div ref={row.ref} onScroll={row.onScroll} className={clsx(className, row.fade)} {...rest}>
      {children}
    </div>
  );
}
