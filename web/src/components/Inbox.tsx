import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import clsx from "clsx";
import { Bell } from "lucide-react";

import { api } from "../api";
import type { Inbox } from "../gen/Inbox";
import type { InboxItem } from "../gen/InboxItem";
import { ago } from "./ui";

/** The popover with what the person was told, shown from the top bar or, on a phone, from More. */
export const INBOX_ID = "inbox";

export const inboxQuery = queryOptions({ queryKey: ["inbox"], queryFn: () => api<Inbox>("/inbox") });

function useMarkRead() {
  const qc = useQueryClient();

  return useMutation({
    mutationFn: (keys: string[] | null) => api<null>("/inbox/read", { method: "POST", body: keys ? { keys } : {} }),
    onSettled: () => void qc.invalidateQueries({ queryKey: ["inbox"] }),
  });
}

export function openInbox() {
  document.getElementById(INBOX_ID)?.showPopover();
}

/** The bell in the top bar, with how many are unread. */
export function InboxButton() {
  const unread = useQuery(inboxQuery).data?.unread ?? 0;

  return (
    <button
      type="button"
      popoverTarget={INBOX_ID}
      aria-label={unread ? `Notifications: ${unread} unread` : "Notifications"}
      title="Notifications"
      className="relative flex size-9 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg"
    >
      <Bell size={17} strokeWidth={1.8} aria-hidden="true" />
      {unread > 0 && (
        <span aria-hidden="true" className="absolute top-1 right-1 flex min-w-4 items-center justify-center rounded-full bg-accent px-1 font-mono text-[10px] leading-4 text-[#1a0f06]">
          {unread > 99 ? "99+" : unread}
        </span>
      )}
    </button>
  );
}

/**
 * What Stithy told the person (an agent asking, a step of theirs, a budget at 80%, what nobody acted
 * on, a plugin's notice), whether or not push or email told them too: newest first, unread marked,
 * each leading to its task, session or page.
 */
export function InboxPopover() {
  const inbox = useQuery(inboxQuery);
  const read = useMarkRead();
  const router = useRouter();
  const items = inbox.data?.items ?? [];

  const open = (item: InboxItem) => {
    if (!item.read) read.mutate([item.key]);

    if (!item.url) return;

    document.getElementById(INBOX_ID)?.hidePopover();
    router.history.push(item.url);
  };

  return (
    <div
      id={INBOX_ID}
      popover="auto"
      role="dialog"
      aria-label="Notifications"
      className="m-auto max-h-[min(36rem,calc(100dvh-4rem))] w-[min(28rem,calc(100vw-2rem))] flex-col overflow-hidden rounded-xl border border-line-strong bg-panel text-fg shadow-xl backdrop:bg-black/40 [&:popover-open]:flex"
    >
      <div className="flex items-center gap-2 border-b border-line px-4 py-3">
        <h2 className="flex-1 text-[14px] font-semibold">Notifications</h2>
        {(inbox.data?.unread ?? 0) > 0 && (
          <button type="button" onClick={() => read.mutate(null)} className="text-[12.5px] text-accent hover:underline">
            Mark all read
          </button>
        )}
      </div>
      {items.length === 0 ? (
        <p className="px-4 py-6 text-[13px] text-subtle">
          Nothing yet. What Stithy tells you (an agent asks, a step is yours) shows here, also when push and email are off.
        </p>
      ) : (
        <ul className="min-h-0 flex-1 overflow-auto py-1">
          {items.map((item) => (
            <li key={item.key}>
              <button type="button" onClick={() => open(item)} className="flex w-full items-start gap-2.5 px-4 py-2.5 text-left hover:bg-surface">
                <span className={clsx("mt-1.5 size-2 shrink-0 rounded-full", item.read ? "bg-transparent" : "bg-accent")} aria-hidden="true" />
                <span className="min-w-0 flex-1">
                  <span className={clsx("block text-[13.5px] [overflow-wrap:anywhere]", item.read ? "text-fg-2" : "font-medium text-fg")}>
                    {item.title}
                    {!item.read && <span className="sr-only"> (unread)</span>}
                  </span>
                  {item.body && <span className="mt-0.5 line-clamp-2 block text-[12.5px] text-muted [overflow-wrap:anywhere]">{item.body}</span>}
                  {!item.url && <span className="mt-0.5 block text-[12px] text-subtle">Deleted since</span>}
                </span>
                <span className="shrink-0 text-[11.5px] text-subtle">{ago(item.at)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
