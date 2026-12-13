import { useQuery } from "@tanstack/react-query";

import { sessionQuery } from "../auth";
import type { ModelLocation } from "../gen/ModelLocation";
import { modelLocationsQuery } from "../queries";
import { SettingsIntro } from "./SettingsIntro";
import { ErrorText } from "./ui";

const where: Record<ModelLocation, { name: string; reads: string }> = {
  cloud: { name: "Cloud", reads: "Public and internal" },
  on_prem: { name: "Your servers", reads: "Up to confidential" },
  local: { name: "This machine", reads: "All of it, also restricted" },
};

/** Settings → Agents → Models: where models run, which decides the labels they may read (files, knowledge). */
export function ModelLocations() {
  const view = useQuery(modelLocationsQuery);
  // The daemon config is the server's: admins are told how to set it, the others whom to ask.
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const rules = view.data?.locations;

  if (!rules) return <ErrorText error={view.error} />;

  return (
    <div role="group" aria-label="Where models run" className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3">
      <SettingsIntro docs="knowledge#labels">
        Where models run decides what they may read: task files and knowledge carry a label. A model no rule names counts as in the cloud{admin ? <>; set them with <code className="font-mono text-fg-2">[[model_locations]]</code> in the daemon config</> : "; an admin sets them in the daemon config"}.
      </SettingsIntro>
      <ul aria-label="Where a model may run" className="flex flex-col gap-0.5 text-[12px] text-subtle">
        {(["cloud", "on_prem", "local"] as const).map((l) => (
          <li key={l}>
            <span className="text-fg-2">{where[l].name}</span>: reads {where[l].reads.toLowerCase()}
          </li>
        ))}
      </ul>
      {rules.length === 0 ? (
        <p className="text-[12.5px] text-fg-2">Every model counts as in the cloud: it reads what is public or internal.</p>
      ) : (
        <table aria-label="Model locations" className="w-full text-left text-[12px]">
          <thead className="text-subtle">
            <tr>
              <th className="py-1 font-normal">Model id starts with</th>
              <th className="py-1 font-normal">Runs on</th>
              <th className="py-1 font-normal max-sm:hidden">Reads</th>
            </tr>
          </thead>
          <tbody className="text-fg-2">
            {rules.map((r) => (
              <tr key={r.model}>
                <td className="py-0.5 font-mono break-all">{r.model}</td>
                <td>{where[r.location].name}</td>
                <td className="max-sm:hidden">{where[r.location].reads}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
