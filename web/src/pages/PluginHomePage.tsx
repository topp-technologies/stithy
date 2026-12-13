import { useQuery } from "@tanstack/react-query";
import { getRouteApi, useNavigate } from "@tanstack/react-router";

import { BackButton } from "../components/BackButton";
import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { PageHeader } from "../components/ui";
import { homeViewsQuery } from "../queries";
import { viewKey } from "../views";

const route = getRouteApi("/app/apps/$pluginId/$viewId");

/** A page a plugin adds outside projects, opened from the account menu, Settings or the command palette (up: Settings). */
export function PluginHomePage() {
  const { pluginId, viewId } = route.useParams();
  const navigate = useNavigate();
  const views = useQuery(homeViewsQuery);
  const view = views.data?.find((v) => viewKey(v) === `${pluginId}/${viewId}`);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader title={view?.view.name ?? "A plugin's page"} appTitle leading={<BackButton up={() => void navigate({ to: "/settings" })} />} aside={view && <PluginAbout view={view} />} />
      {view ? (
        <PluginFrame key={viewKey(view)} view={view} onBack={() => void navigate({ to: "/projects" })} backLabel="Back to the projects" className="min-h-0 flex-1" />
      ) : (
        views.data && <p className="p-5 text-[13.5px] text-muted">This page isn&apos;t here: its plugin was removed or turned off.</p>
      )}
    </div>
  );
}
