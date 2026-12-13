// Automations' views, in the automations plugin's frame: its page (the
// project's automations, their runs, the editor) and the runs across
// projects on the home page. Built by vite.views.config.ts.

import "../views.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";

import { api } from "../../api";
import { sessionQuery } from "../../auth";
import { ConfirmHost } from "../../components/Confirm";
import { flowKindsQuery, harnessCatalogQuery } from "../../queries";
import type { SessionInfo } from "../../gen/SessionInfo";
import type { UserView } from "../../gen/UserView";
import { connect } from "../frame";
import { AutomationsPage } from "./Automations";
import { AutomationEditorPage } from "./Editor";
import { startAt, useAt } from "./nav";
import { AutomationProposalCard } from "./ProposalCard";
import { ownPath, proposalQuery } from "./queries";
import { RunsPage } from "./Runs";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

/** The list, or an automation's editor. */
function Page({ projectId }: { projectId: string }) {
  const at = useAt();

  return at ? <AutomationEditorPage key={at} projectId={projectId} at={at} /> : <AutomationsPage projectId={projectId} />;
}

/** Beside the assistant: what it proposed, while it waits. */
function Proposal({ projectId }: { projectId: string }) {
  const proposal = useQuery(proposalQuery(projectId)).data;

  return proposal ? <AutomationProposalCard key={proposal.created_at} projectId={projectId} proposal={proposal} /> : null;
}

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  const stithy = await connect(ownPath);
  const projectId = stithy.project ?? "";

  const assistant = stithy.place === "assistant";

  startAt(stithy.at, assistant ? `/p/${projectId}/views/automations/automations` : null);
  // What the app loads before it shows a page: the steps and triggers there are, the agents' kinds.
  await Promise.all([qc.ensureQueryData(flowKindsQuery), qc.ensureQueryData(harnessCatalogQuery)]);
  // Who is looking, as the app's own parts ask for them.
  const users = await api<UserView[]>("/users").catch((): UserView[] => []);
  const me = users.find((u) => u.id === stithy.person);

  if (me) {
    const user = { id: me.id, username: me.username, display_name: me.display_name, is_admin: me.is_admin, disabled: me.disabled, service: me.service, created_at: me.created_at };

    const info: SessionInfo = { user, csrf_token: "", runs_as: null };

    qc.setQueryData(sessionQuery.queryKey, info);
  }

  // The plugin says its automations changed (a run went on, one was saved), and agents changed: asked again.
  stithy.on("plugin_changed", () => void qc.invalidateQueries({ queryKey: ["automations"] }));
  stithy.on("session", () => void qc.invalidateQueries({ queryKey: ["agents"] }));

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        {assistant ? (
          <Proposal projectId={projectId} />
        ) : stithy.place === "home" ? (
          <RunsPage />
        ) : (
          <div className="flex h-dvh flex-col overflow-y-auto">
            <Page projectId={projectId} />
          </div>
        )}
        <ConfirmHost />
      </QueryClientProvider>
    </StrictMode>,
  );
}

void start();
