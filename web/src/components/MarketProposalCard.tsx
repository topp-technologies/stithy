import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useRouterState } from "@tanstack/react-router";
import { Check, Store, X } from "lucide-react";

import { api, type MarketplaceProposal } from "../api";
import { marketplaceQuery } from "../queries";
import { Button, ErrorText } from "./ui";

const kindWords = { plugin: "a plugin", workflow: "a workflow", block: "a block", item: "" } as const;

/** What the assistant proposed from the marketplace: opened there, installed or added by the person; never by the assistant. */
export function MarketProposalCard({ projectId, proposal }: { projectId: string; proposal: MarketplaceProposal }) {
  const qc = useQueryClient();
  const here = useRouterState({ select: (s) => s.location.href });
  const market = useQuery(marketplaceQuery);
  const offer = market.data?.offers.find((o) => o.catalog === proposal.catalog && o.entry.kind === proposal.kind && o.entry.id === proposal.id);
  // A plugin shows as installed; a workflow, block or item can be added again, so the person says when.
  const installed = proposal.kind === "plugin" && !!offer?.installed;

  const close = useMutation({
    mutationFn: (taken: boolean) => api(`/projects/${projectId}/assistant/market-proposal/close`, { method: "POST", body: { taken } }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["assistant", projectId] }),
  });

  const back = { back: here, backLabel: "the assistant" };
  const category = proposal.kind === "workflow" ? "workflows" : proposal.kind === "block" ? "blocks" : (proposal.category ?? "").replace("/", ".");
  const what = proposal.kind === "item" ? "" : kindWords[proposal.kind];

  return (
    <section aria-label="Proposed from the marketplace" className="flex flex-col gap-2 rounded-xl border border-accent bg-accent-soft px-3.5 py-3">
      <div className="flex items-center gap-2">
        <Store size={15} className="text-accent" aria-hidden="true" />
        <b className="flex-1">
          From the marketplace: {proposal.name}
          {what && <span className="font-normal text-muted">, {what}</span>}
        </b>
      </div>
      <p className="text-[13.5px] text-fg-2">{proposal.why}</p>
      <p className="text-[12.5px] text-subtle">{proposal.kind === "plugin" ? "You install it yourself, seeing what it may do: the assistant doesn’t." : "You add it yourself, in the marketplace: the assistant doesn’t."}</p>
      <div className="flex flex-wrap items-center justify-end gap-2">
        {installed ? (
          <>
            <span className="flex items-center gap-1 text-[13px] text-working">
              <Check size={13} aria-hidden="true" />
              Installed
            </span>
            <Button variant="primary" disabled={close.isPending} onClick={() => close.mutate(true)}>
              Done
            </Button>
          </>
        ) : (
          <>
            <Button disabled={close.isPending} onClick={() => close.mutate(false)}>
              <X size={14} aria-hidden="true" />
              Dismiss
            </Button>
            {proposal.kind !== "plugin" && (
              <Button disabled={close.isPending} onClick={() => close.mutate(true)}>
                I added it
              </Button>
            )}
            {proposal.kind === "plugin" ? (
              <Link to="/marketplace/plugin/$catalog/$pluginId" params={{ catalog: proposal.catalog, pluginId: proposal.id }} className="inline-flex h-9 items-center rounded-md bg-accent px-3 text-[13.5px] font-bold text-on-accent hover:brightness-110 max-sm:min-h-10">
                Open in the marketplace
              </Link>
            ) : (
              <Link to="/marketplace/$category" params={{ category }} search={{ q: proposal.name, ...back }} className="inline-flex h-9 items-center rounded-md bg-accent px-3 text-[13.5px] font-bold text-on-accent hover:brightness-110 max-sm:min-h-10">
                Open in the marketplace
              </Link>
            )}
          </>
        )}
      </div>
      <ErrorText error={close.error} />
    </section>
  );
}
