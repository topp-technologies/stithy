import { useState } from "react";
import { getRouteApi, useNavigate } from "@tanstack/react-router";

import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame, type BarButton } from "../components/PluginFrame";
import { barIcon } from "../components/useApps";
import { Button, PageHeader } from "../components/ui";
import { usePluginViews, viewKey } from "../views";

const route = getRouteApi("/app/p/$projectId/views/$pluginId/$viewId");

/** A page a plugin adds to a project, in the top bar beside the apps. */
export function PluginPage() {
  const { projectId, pluginId, viewId } = route.useParams();
  const { at } = route.useSearch();
  const navigate = useNavigate();
  // The view says where in it the person is: kept in the address, without a new step back.
  const onAt = (next: string | null) => void navigate({ to: ".", search: { at: next ?? undefined }, replace: true });
  const view = usePluginViews(projectId, "page").find((v) => viewKey(v) === `${pluginId}/${viewId}`);
  const back = () => void navigate({ to: "/p/$projectId/board", params: { projectId } });
  // The buttons the page puts into the bar (`stithy.bar`), and how to tell it one was pressed.
  const [bar, setBar] = useState<{ buttons: BarButton[]; press: (id: string) => void }>({ buttons: [], press: () => {} });

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader title={view?.view.name ?? "A plugin's page"} appTitle aside={view && <PluginAbout view={view} />}>
        {bar.buttons.length > 0 && <BarButtons buttons={bar.buttons} press={bar.press} />}
      </PageHeader>
      {view ? (
        <PluginFrame key={viewKey(view)} view={view} projectId={projectId} at={at} onAt={onAt} onBack={back} onBar={(buttons, press) => setBar({ buttons, press })} className="min-h-0 flex-1" />
      ) : (
        <p className="p-5 text-[13.5px] text-muted">This page isn&apos;t here: its plugin was removed or turned off, or isn&apos;t used in this project.</p>
      )}
    </div>
  );
}

/** A plugin page's buttons, as Stithy draws its own: the main one in the accent; on a phone the others as their icon. */
function BarButtons({ buttons, press }: { buttons: BarButton[]; press: (id: string) => void }) {
  return (
    <div className="flex items-center gap-2 max-sm:ml-auto">
      {buttons.map((b) => {
        const Icon = barIcon(b.icon);

        return (
          <Button key={b.id} variant={b.primary ? "primary" : "secondary"} disabled={b.disabled} title={b.title} onClick={() => press(b.id)}>
            {Icon && <Icon size={16} aria-hidden="true" />}
            <span className={Icon && !b.primary ? "max-sm:sr-only" : undefined}>{b.label}</span>
          </Button>
        );
      })}
    </div>
  );
}
