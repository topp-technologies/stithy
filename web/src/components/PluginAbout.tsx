import { useId } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Puzzle } from "lucide-react";

import type { PluginView } from "../api";
import { sessionQuery } from "../auth";
import { accessWords } from "../views";
import { pluginsQuery } from "../queries";
import { pluginPage } from "../pages/Marketplace";

/**
 * A plugin's page, tab or section shows as Stithy's own; this button says
 * whose it is: the plugin, its version and author, and what it may do as
 * the person looking (in the browser's popover: above everything, closed
 * by Esc or a click elsewhere).
 */
export function PluginAbout({ view, className }: { view: PluginView; className?: string }) {
  const id = useId();
  const isAdmin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const plugin = useQuery({ ...pluginsQuery, enabled: isAdmin }).data?.find((p) => p.manifest.id === view.plugin && p.owner === undefined);

  return (
    <>
      <button
        type="button"
        popoverTarget={id}
        aria-label={`About the plugin ${view.plugin_name}`}
        title={`A part of the plugin ${view.plugin_name}`}
        className={`flex size-8 shrink-0 items-center justify-center rounded-md text-subtle hover:bg-surface-2 hover:text-fg ${className ?? ""}`}
      >
        <Puzzle size={15} aria-hidden="true" />
      </button>
      <div id={id} popover="auto" role="dialog" aria-label={`About the plugin ${view.plugin_name}`} className="m-auto w-[min(22rem,calc(100vw-2rem))] rounded-xl border border-line-strong bg-panel p-4 text-fg shadow-xl backdrop:bg-black/40">
        <p className="text-[14px] font-semibold">{view.plugin_name}</p>
        <p className="mt-0.5 font-mono text-[12px] text-subtle">
          {view.version}
          {view.author && ` · by ${view.author}`}
        </p>
        <p className="mt-3 text-[13px] text-fg-2">
          {view.view.name} is a part of this plugin. It {accessWords(view)}.
        </p>
        {plugin && (
          <Link {...pluginPage(plugin)} className="mt-3 inline-block text-[13px] text-accent hover:underline">
            Its page in the marketplace
          </Link>
        )}
      </div>
    </>
  );
}
