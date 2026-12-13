import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Bell, Bot, ChevronRight, CircleUser, Puzzle, Server, Store, Users, type LucideIcon } from "lucide-react";

import { sessionQuery } from "../auth";
import { homeViewsQuery } from "../queries";
import { viewIcon } from "./useApps";
import { useMultiUser } from "../system";

export const rowClass = "flex min-h-12 items-center gap-3 px-4 py-2.5 text-fg-2 hover:bg-surface-2";

/** One page of the settings. */
export interface SettingsPageLink {
  label: string;
  hint: string;
  to: string;
  icon: LucideIcon;
  /** Shown to admins only. */
  adminOnly?: boolean;
  /** Shown only where several people sign in. */
  team?: boolean;
}

/** The core's settings pages, in the index's order. */
export const SETTINGS_PAGES = [
  { label: "Account", hint: "display name, password, plugins acting as you", to: "/account", icon: CircleUser },
  { label: "Notifications", hint: "on this device, by e-mail, per project", to: "/settings/notifications", icon: Bell },
  { label: "Agents", hint: "ready-made agents, profiles, models, usage limits, prices", to: "/settings/agents", icon: Bot },
  { label: "System", hint: "sandbox, harnesses and versions", to: "/settings/system", icon: Server },
  { label: "Marketplace", hint: "add and manage plugins: coding agents, trackers, steps, pages; workflows and blocks", to: "/marketplace/all", icon: Store },
  { label: "Plugins", hint: "your own, those shared with you, who manages them, the policy", to: "/settings/plugins", icon: Puzzle, team: true },
  { label: "Users", hint: "add users, reset passwords, admins, groups", to: "/settings/users", icon: Users, adminOnly: true },
] as const satisfies SettingsPageLink[];

/** The settings pages this user may open: the core's, then plugins' pages outside projects. */
export function useSettingsPages(): SettingsPageLink[] {
  const session = useQuery(sessionQuery).data;
  const isAdmin = session?.user.is_admin ?? false;
  const homes = useQuery({ ...homeViewsQuery, enabled: !!session }).data ?? [];
  const team = useMultiUser();
  const core: SettingsPageLink[] = SETTINGS_PAGES.filter((p: SettingsPageLink) => (isAdmin || !p.adminOnly) && (team || !p.team));

  const plugins = homes.map((v): SettingsPageLink => ({ label: v.view.name, hint: `a page of ${v.plugin_name}`, to: `/apps/${v.plugin}/${v.view.id}`, icon: viewIcon(v.view.icon) }));

  return [...core, ...plugins];
}

/** The settings index: a row per page. */
export function SettingsLinks() {
  const pages = useSettingsPages();

  return (
    <nav aria-label="Settings pages" className="flex flex-col divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
      {pages.map(({ label, hint, to, icon: Icon }) => (
        <Link key={to} /* SAFETY: Stithy's pages and plugins' (/apps/…), by their paths. */ to={to as never} className={rowClass}>
          <Icon size={17} aria-hidden="true" />
          <span className="flex-1">
            {label} {hint && <span className="text-subtle">· {hint}</span>}
          </span>
          <ChevronRight size={16} className="text-subtle" aria-hidden="true" />
        </Link>
      ))}
    </nav>
  );
}
