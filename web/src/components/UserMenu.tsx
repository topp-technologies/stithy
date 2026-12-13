import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { CircleUser, GraduationCap, LogOut, Puzzle, Users } from "lucide-react";

import { sessionQuery, useLogout } from "../auth";
import { displayName } from "../users";
import { Avatar } from "./Avatar";
import { tutorialLabel, useTutorial } from "../tutorial/Tour";
import { homeViewsQuery } from "../queries";
import { viewKey } from "../views";

const itemClass =
  "flex min-h-9 w-full items-center gap-2.5 rounded-md px-2.5 text-left text-[13px] text-fg-2 outline-none hover:bg-surface-2 focus-visible:bg-surface-2";

/** The avatar in the top bar: account, users (admins) and log out. */
export function UserMenu() {
  const user = useQuery(sessionQuery).data?.user;
  const logout = useLogout();
  const [open, setOpen] = useState(false);
  const tutorial = useTutorial();
  // Plugins' pages outside projects.
  const pages = useQuery({ ...homeViewsQuery, enabled: !!user }).data ?? [];
  const root = useRef<HTMLDivElement>(null);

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

  if (!user) return null;
  const close = () => setOpen(false);

  return (
    <div ref={root} className="relative">
      <button
        type="button"
        title={displayName(user)}
        aria-label={`Account menu for ${displayName(user)}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex rounded-full hover:brightness-125"
      >
        <Avatar user={user} className="!size-[34px] font-bold" />
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Account"
          className="absolute top-full right-0 z-40 mt-2 flex w-56 flex-col rounded-lg border border-line-strong bg-panel p-1 shadow-xl"
        >
          <div className="px-2.5 py-2">
            <p className="truncate font-medium text-fg">{displayName(user)}</p>
            <p className="truncate font-mono text-[12px] text-subtle">{user.username}</p>
          </div>
          <Link to="/account" role="menuitem" onClick={close} className={itemClass}>
            <CircleUser size={15} aria-hidden="true" /> Account
          </Link>
          {user.is_admin && (
              <Link to="/settings/users" role="menuitem" onClick={close} className={itemClass}>
                <Users size={15} aria-hidden="true" /> Users
              </Link>
            )}
          {pages.map((v) => (
            <Link key={viewKey(v)} to="/apps/$pluginId/$viewId" params={{ pluginId: v.plugin, viewId: v.view.id }} role="menuitem" onClick={close} className={itemClass}>
              <Puzzle size={15} aria-hidden="true" /> {v.view.name}
            </Link>
          ))}
          {tutorial && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                close();
                tutorial.start();
              }}
              className={itemClass}
            >
              <GraduationCap size={15} aria-hidden="true" /> {tutorialLabel(tutorial, "Tutorial")}
            </button>
          )}
          <button type="button" role="menuitem" onClick={() => logout.mutate()} className={itemClass}>
            <LogOut size={15} aria-hidden="true" /> Log out
          </button>
        </div>
      )}
    </div>
  );
}
