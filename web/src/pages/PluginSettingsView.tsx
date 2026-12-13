import { useQuery } from "@tanstack/react-query";
import { getRouteApi, useNavigate } from "@tanstack/react-router";

import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { BackButton } from "../components/BackButton";
import { PageHeader } from "../components/ui";
import { pluginsQuery } from "../queries";
import { pluginPage } from "./Marketplace";

const route = getRouteApi("/app/settings/plugins/$pluginId/$viewId");

/** A plugin's own settings page, for admins: its frame, without a project. */
export function PluginSettingsView() {
  const { pluginId, viewId } = route.useParams();
  const navigate = useNavigate();
  const plugins = useQuery(pluginsQuery);
  const plugin = plugins.data?.find((p) => p.manifest.id === pluginId && p.state === "running");
  const spec = plugin?.manifest.views.find((v) => v.id === viewId && v.place === "settings");
  const back = () => void navigate(plugin ? pluginPage(plugin) : { to: "/marketplace/$category", params: { category: "installed" } });

  const view = plugin && spec ? { plugin: pluginId, plugin_name: plugin.manifest.name, version: plugin.manifest.version, author: plugin.manifest.author, view: spec, official: plugin.catalog === "stithy", api: [] } : null;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader title={spec?.name ?? "A plugin's settings"} leading={<BackButton up={back} />} aside={view && <PluginAbout view={view} />} />
      {view ? (
        <PluginFrame key={`${pluginId}/${viewId}`} view={view} onBack={back} backLabel="Back to the plugin" className="min-h-0 flex-1" />
      ) : (
        plugins.data && <p className="p-5 text-[13.5px] text-muted">This page isn&apos;t here: its plugin was removed or turned off, or you aren&apos;t an admin.</p>
      )}
    </div>
  );
}
