import { useEffect, useRef, useState, type CSSProperties, type FormEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import clsx from "clsx";
import { useQuery } from "@tanstack/react-query";
import { ArrowUpRight, Check, Circle, GitMerge, GitPullRequest, GitPullRequestClosed, GitPullRequestDraft, Link2, RefreshCw, Ticket, X } from "lucide-react";

import type { Task, TaskLink } from "../api";
import { systemQuery, useAddLink, useRemoveLink, useSyncTicket } from "../queries";
import { Button, ErrorText, Input } from "./ui";

const prLook = new Map(Object.entries({
  open: { icon: GitPullRequest, color: "#46a758", label: "Open" },
  draft: { icon: GitPullRequestDraft, color: "#8b8d98", label: "Draft" },
  merged: { icon: GitMerge, color: "#8e4ec6", label: "Merged" },
  closed: { icon: GitPullRequestClosed, color: "#e5484d", label: "Closed" },
}));

const phaseColor = new Map(Object.entries({ todo: "#8b8d98", active: "#0090ff", done: "#46a758" }));

const ciLook = new Map(Object.entries({
  success: { color: "#46a758", label: "Checks passed" },
  failure: { color: "#e5484d", label: "Checks failed" },
  pending: { color: "#ffc53d", label: "Checks running" },
}));

/** What the badge says: "#12", "!7", "ENG-926", or the host of a plain link. */
export function linkShortName(link: TaskLink): string {
  if (link.provider === "web") {
    try {
      return new URL(link.url).hostname;
    } catch {
      return link.url;
    }
  }

  const number = /[#!]\d+$/.exec(link.external_id);

  return number ? number[0] : link.external_id;
}

function describe(link: TaskLink): string {
  const state = link.kind === "pull_request" ? (prLook.get(link.state)?.label ?? link.state) : link.state;
  const ci = link.ci ? ciLook.get(link.ci)?.label : null;

  return [link.external_id === link.url ? null : link.external_id, link.title, state, ci].filter(Boolean).join(" · ");
}

/** A compact badge linking out to the ticket or pull request; `plain` renders it without the link. */
export function LinkBadge({ link, plain, compact, className }: { link: TaskLink; plain?: boolean; compact?: boolean; className?: string }) {
  const pr = link.kind === "pull_request" ? (prLook.get(link.state) ?? null) : null;
  const Icon = link.kind === "pull_request" ? (pr?.icon ?? GitPullRequest) : link.provider === "web" ? Link2 : Ticket;
  const color = pr?.color ?? (link.phase ? phaseColor.get(link.phase) : undefined) ?? "#8b8d98";
  const ci = link.ci ? ciLook.get(link.ci) : null;
  const trackers = useTrackers();

  const body = (
    <>
      <Icon size={12} style={{ color }} aria-hidden="true" className="shrink-0" />
      <span className="truncate font-mono">
        {/* On a card, one chip says where the ticket is: "GitHub #1" (a Jira key says it itself). */}
        {compact && link.kind === "ticket" && trackers.numbered(link.provider) ? `${trackers.name(link.provider)} ` : ""}
        {linkShortName(link)}
      </span>
      {/* An open ticket's state is the usual one: on a card only a finished one's is worth the room. */}
      {link.kind === "ticket" && link.state && (!compact || link.phase === "done") && (
        <span className="truncate text-subtle" style={link.phase === "done" ? { color } : undefined}>
          {link.state}
        </span>
      )}
      {ci && (
        <span aria-hidden="true" className="flex shrink-0 items-center" style={{ color: ci.color }}>
          {link.ci === "success" ? <Check size={11} strokeWidth={3} /> : link.ci === "failure" ? <X size={11} strokeWidth={3} /> : <Circle size={7} fill="currentColor" />}
        </span>
      )}
    </>
  );

  const look = clsx(
    "inline-flex max-w-full min-w-0 items-center gap-1 rounded-md border border-line-strong bg-[#1b1813] px-1.5 text-[11px] leading-[18px] text-fg-2",
    className,
  );

  if (plain) return <span className={look}>{body}</span>;

  return <HoverLink link={link} className={clsx(look, "relative z-10 hover:border-[#3a332a] hover:text-fg")} body={body} icon={<Icon size={14} style={{ color }} aria-hidden="true" className="shrink-0" />} color={color} />;
}

/** The trackers' names by id, from their plugins; links of one without a plugin go by its id. */
function useTrackers() {
  const trackers = useQuery(systemQuery).data?.trackers ?? [];

  return {
    name: (id: string) => (id === "web" ? "Link" : (trackers.find((t) => t.id === id)?.label ?? id)),
    /** Its issues are numbered per repository (`#1`): a card says whose. */
    numbered: (id: string) => trackers.some((t) => t.id === id && t.pull_requests && t.issues !== "never"),
  };
}

/**
 * The badge's link, with a card on hover or focus: where it is, its key and title, its state in its
 * colour and the checks. In the top layer, so a card's or a row's edge doesn't cut it; devices
 * without hover open the link on a tap, as before.
 */
function HoverLink({ link, className, body, icon, color }: { link: TaskLink; className: string; body: ReactNode; icon: ReactNode; color: string }) {
  const anchor = useRef<HTMLAnchorElement>(null);
  const timer = useRef<number>(undefined);
  const [place, setPlace] = useState<CSSProperties | null>(null);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const show = (delay: number) => {
    if (!window.matchMedia("(hover: hover)").matches) return;
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      const at = anchor.current?.getBoundingClientRect();

      if (!at) return;
      const width = 300;
      const below = window.innerHeight - at.bottom > 170;
      setPlace({
        left: Math.max(8, Math.min(at.left, window.innerWidth - width - 8)),
        width,
        ...(below ? { top: at.bottom + 6 } : { bottom: window.innerHeight - at.top + 6 }),
      });
    }, delay);
  };

  const hide = () => {
    window.clearTimeout(timer.current);
    setPlace(null);
  };

  const pr = link.kind === "pull_request" ? prLook.get(link.state) : undefined;
  const state = pr?.label ?? link.state;
  const ci = link.ci ? ciLook.get(link.ci) : null;
  const trackers = useTrackers();
  const where = link.kind === "pull_request" ? `${trackers.name(link.provider)} pull request` : trackers.name(link.provider);

  return (
    <>
      <a
        ref={anchor}
        href={link.url}
        target="_blank"
        rel="noopener noreferrer"
        aria-label={describe(link)}
        onClick={(e) => e.stopPropagation()}
        onMouseEnter={() => show(250)}
        onMouseLeave={hide}
        onFocus={() => show(0)}
        onBlur={hide}
        className={className}
      >
        {body}
      </a>
      {place &&
        createPortal(
          <div
            role="tooltip"
            data-link-card
            style={place}
            className="pointer-events-none fixed z-[1000] flex flex-col gap-2 rounded-xl border border-line-strong bg-panel p-3 text-[12.5px] text-fg-2 shadow-2xl"
          >
            <div className="flex items-center gap-2">
              {icon}
              <span className="text-[11.5px] text-muted">{where}</span>
              {link.provider !== "web" && <span className="truncate font-mono text-[11.5px] text-fg">{linkShortName(link)}</span>}
              <span className="flex-1" />
              {state && (
                <span className="shrink-0 rounded-full px-2 py-px text-[11px] font-medium" style={{ color, background: `${color}26` }}>
                  {state}
                </span>
              )}
            </div>
            {link.title && <p className="line-clamp-3 text-[13px] leading-snug font-medium text-fg">{link.title}</p>}
            {ci && (
              <p className="flex items-center gap-1.5 text-[12px]" style={{ color: ci.color }}>
                <Circle size={7} fill="currentColor" aria-hidden="true" /> {ci.label}
              </p>
            )}
            <p className="flex items-center gap-1 border-t border-line pt-2 text-[11.5px] text-subtle">
              <span className="truncate">{link.provider === "web" ? link.url : `Opens in ${trackers.name(link.provider)}`}</span>
              <ArrowUpRight size={12} aria-hidden="true" className="shrink-0" />
            </p>
          </div>,
          document.body,
        )}
    </>
  );
}

/** Badges for a board card: pull requests first, then tickets. */

export function LinkBadges({ links, className }: { links: TaskLink[]; className?: string }) {
  if (!links.length) return null;
  const sorted = [...links].sort((a, b) => (a.kind === b.kind ? 0 : a.kind === "pull_request" ? -1 : 1));

  return (
    <ul aria-label="Links" className={clsx("flex flex-wrap gap-1", className)}>
      {sorted.map((l) => (
        <li key={l.id} className="min-w-0">
          <LinkBadge link={l} compact />
        </li>
      ))}
    </ul>
  );
}

/** The task page's list of links, with adding and removing. */
export function TaskLinks({ task }: { task: Task }) {
  const add = useAddLink();
  const remove = useRemoveLink();
  const sync = useSyncTicket(task.id);
  // The ticket the task was imported from: it can be synced on its own.
  const imported = (l: TaskLink) => l.kind === "ticket" && l.provider === task.source && l.external_id === task.external_ref;
  const [adding, setAdding] = useState(false);
  const [url, setUrl] = useState("");

  const submit = (e: FormEvent) => {
    e.preventDefault();
    add.mutate(
      // Known trackers are recognised from the URL; any other page is a plain link.
      { taskId: task.id, url, kind: "ticket" },
      {
        onSuccess: () => {
          setUrl("");
          setAdding(false);
        },
      },
    );
  };

  return (
    <section className="mb-5 flex flex-col gap-1.5">
      <h2 className="flex items-center justify-between text-[11px] tracking-wide text-subtle">
        LINKS
        {!adding && (
          <button type="button" onClick={() => setAdding(true)} className="text-accent">
            + Add
          </button>
        )}
      </h2>
      {task.links.length === 0 && !adding && <p className="text-[12px] text-subtle">No pull requests or tickets yet.</p>}
      <ul className="flex flex-col gap-1">
        {task.links.map((l) => (
          <li key={l.id} className="flex min-w-0 items-center gap-1.5">
            <a
              href={l.url}
              target="_blank"
              rel="noopener noreferrer"
              title={describe(l)}
              className="flex min-w-0 flex-1 items-center gap-2 rounded-lg border border-line bg-surface px-2.5 py-1.5 hover:bg-surface-2"
            >
              <LinkBadge link={l} plain className="shrink-0" />
              <span className="truncate text-[12px] text-fg-2">
                {l.title}
              </span>
            </a>
            {imported(l) && (
              <button
                type="button"
                aria-label={`Sync ${linkShortName(l)} now`}
                title="Sync with the tracker now (closed or reopened too)"
                onClick={() => sync.mutate()}
                disabled={sync.isPending}
                className="flex size-8 shrink-0 items-center justify-center rounded-md text-subtle hover:bg-surface-2 hover:text-fg disabled:opacity-60 max-sm:size-11"
              >
                <RefreshCw size={14} aria-hidden="true" className={clsx(sync.isPending && "animate-spin")} />
              </button>
            )}
            <button
              type="button"
              aria-label={`Remove link ${linkShortName(l)}`}
              title="Remove link"
              onClick={() => remove.mutate({ taskId: task.id, linkId: l.id })}
              className="flex size-8 shrink-0 items-center justify-center rounded-md text-subtle hover:bg-surface-2 hover:text-fg max-sm:size-11"
            >
              <X size={14} aria-hidden="true" />
            </button>
          </li>
        ))}
      </ul>
      {adding && (
        <form onSubmit={submit} className="flex flex-col gap-2">
          <Input
            autoFocus
            type="url"
            required
            aria-label="Link URL"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://github.com/owner/repo/pull/12"
            className="text-[12px]"
          />
          <div className="flex justify-end gap-2">
            <Button
              onClick={() => {
                setAdding(false);
                add.reset();
              }}
            >
              Cancel
            </Button>
            <Button type="submit" variant="primary" disabled={add.isPending || !url.trim()}>
              Add link
            </Button>
          </div>
        </form>
      )}
      <ErrorText error={add.error ?? remove.error ?? sync.error} />
    </section>
  );
}
