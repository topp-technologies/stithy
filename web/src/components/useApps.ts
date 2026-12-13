import { useParams } from "@tanstack/react-router";
import { BookOpen, Bot, Calendar, ChartColumn, Clock, Download, Filter, Flag, Gauge, Inbox, Library, Lightbulb, List, Map as MapIcon, Play, Plus, Puzzle, RefreshCw, Rocket, Search, Settings, Shield, Star, Store, Upload, Zap, type LucideIcon } from "lucide-react";

import { getLastProject } from "../lastProject";
import { apps, type AppEntry } from "../nav";
import { BACKLOG, usePluginViews, viewKey } from "../views";

/** A plugin's page's icon by the name its manifest gives (VIEW_ICONS in crates/core/src/plugin.rs). */
const icons = new Map<string, LucideIcon>([["book", BookOpen], ["bot", Bot], ["calendar", Calendar], ["chart", ChartColumn], ["clock", Clock], ["flag", Flag], ["gauge", Gauge], ["inbox", Inbox], ["lightbulb", Lightbulb], ["list", List], ["map", MapIcon], ["puzzle", Puzzle], ["rocket", Rocket], ["shield", Shield], ["star", Star], ["zap", Zap]]);

/** A plugin's page's icon, by its manifest's name for it; a puzzle piece by default. */
export const viewIcon = (name: string | undefined): LucideIcon => icons.get(name ?? "") ?? Puzzle;

/** The icons a page's bar buttons may name (`stithy.bar`): a page's, and what buttons do. */
const barIcons = new Map<string, LucideIcon>([...icons, ["plus", Plus], ["settings", Settings], ["library", Library], ["refresh", RefreshCw], ["download", Download], ["upload", Upload], ["play", Play], ["filter", Filter], ["search", Search], ["store", Store]]);

/** A bar button's icon by name; none for a name it doesn't know. */
export const barIcon = (name: string | undefined): LucideIcon | undefined => barIcons.get(name ?? "");

/** The apps to show: the core's (the Backlog plugin's page after the Board), the project's other plugin pages, then Settings. */
export function useApps(): AppEntry[] {
  const params = useParams({ strict: false });

  const pages = usePluginViews(params.projectId ?? getLastProject() ?? undefined, "page").map(
    (v): AppEntry => ({ app: `views/${viewKey(v)}`, label: v.view.name, icon: viewIcon(v.view.icon), mobileTab: false, badge: v.view.badge ? v : undefined }),
  );

  const backlog = pages.filter((p) => p.app.startsWith(`views/${BACKLOG}/`));
  const others = pages.filter((p) => !backlog.includes(p));
  const core = apps.filter((a) => a.app !== "settings");

  return [...core.slice(0, 1), ...backlog, ...core.slice(1), ...others, ...apps.filter((a) => a.app === "settings")];
}
