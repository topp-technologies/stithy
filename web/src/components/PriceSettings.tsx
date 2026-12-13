import { queryOptions, useQuery } from "@tanstack/react-query";

import { api } from "../api";
import { sessionQuery } from "../auth";
import type { ModelPrice } from "../gen/ModelPrice";
import type { Prices } from "../gen/Prices";
import { SettingsIntro } from "./SettingsIntro";
import { ErrorText } from "./ui";

const pricesQuery = queryOptions({ queryKey: ["prices"], queryFn: () => api<Prices>("/prices") });

const perMillion = (v: number) => `$${v.toFixed(2)}`;

function PriceTable({ label, prices }: { label: string; prices: ModelPrice[] }) {
  return (
    <table aria-label={label} className="w-full text-left text-[12px] tabular-nums">
      <thead className="text-subtle">
        <tr>
          <th className="py-1 font-normal">Model id starts with</th>
          <th className="py-1 font-normal">Input</th>
          <th className="py-1 font-normal">Output</th>
          <th className="py-1 font-normal">Cache read</th>
        </tr>
      </thead>
      <tbody className="text-fg-2">
        {prices.map((p) => (
          <tr key={p.model}>
            <td className="py-0.5 font-mono break-all">{p.model}</td>
            <td>{perMillion(p.input)}</td>
            <td>{perMillion(p.output)}</td>
            <td>{perMillion(p.cache_read ?? p.input / 10)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** Settings: the prices per model that costs are counted with. */
export function PriceSettings() {
  const current = useQuery(pricesQuery);
  // The daemon config is the server's: admins are told how to set prices, the others whom to ask.
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;
  const v = current.data;

  if (!v) return <ErrorText error={current.error} />;

  return (
    <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3">
      <SettingsIntro docs="deploy#prices">
        Dollars per million tokens, Anthropic's API prices unless {admin ? <code className="font-mono text-fg-2">[[prices]]</code> : "an admin"} sets others in the daemon config.
      </SettingsIntro>
      {v.prices.length > 0 && (
        <>
          <p className="text-[12.5px] font-medium">From the daemon config</p>
          <PriceTable label="Prices from the daemon config" prices={v.prices} />
          <p className="text-[12.5px] font-medium">Built in</p>
        </>
      )}
      <PriceTable label="Built-in prices" prices={v.builtin} />
    </div>
  );
}
