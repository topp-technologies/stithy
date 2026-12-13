import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Link, getRouteApi, useNavigate, useRouterState } from "@tanstack/react-router";
import { Settings2, Sparkles } from "lucide-react";

import { AssistantActions, AssistantChat, useAssistantConversation } from "../components/AssistantChat";
import { BackButton } from "../components/BackButton";
import { usePluginBadge } from "../components/PluginBadge";
import { PluginAbout } from "../components/PluginAbout";
import { PluginFrame } from "../components/PluginFrame";
import { MarketProposalCard } from "../components/MarketProposalCard";
import { StatePill } from "../components/StateDot";
import { WorkflowProposalCard } from "../components/WorkflowProposalCard";
import { harnessAndModel } from "../models";
import { assistantQuery } from "../queries";
import type { PluginView } from "../api";
import { usePluginViews } from "../views";

const route = getRouteApi("/app/p/$projectId/assistant");

/** The assistant on the board: a conversation about the board, its tasks and its workflows. */
export function AssistantPage() {
  const { projectId } = route.useParams();
  const navigate = useNavigate();

  return <AssistantView projectId={projectId} up={() => void navigate({ to: "/p/$projectId/board", params: { projectId } })} />;
}

/**
 * The board assistant's conversation, as its own page (`up`: where its back
 * button goes) or in the panel beside any page of the project (closed with its ×).
 */
export function AssistantView({ projectId, up }: { projectId: string; up?: () => void }) {
  const view = useQuery(assistantQuery(projectId));
  const chat = useAssistantConversation(projectId);
  // What plugins show above the conversation: a proposal of theirs, while there is one.
  const beside = usePluginViews(projectId, "assistant");
  const onWorkflowPage = useRouterState({ select: (st) => st.matches.at(-1)?.routeId === "/app/p/$projectId/workflow" });
  const { session } = chat;
  const settings = view.data?.settings;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className={clsx("flex min-h-13 items-center gap-x-3 border-b border-line px-3 py-2 sm:px-5", !up && "pr-12 sm:pr-12")}>
        {up && <BackButton up={up} />}
        <div className="flex min-w-0 flex-1 items-center gap-2.5">
          <Sparkles size={16} className="shrink-0 text-accent" aria-hidden="true" />
          <h1 className="truncate font-semibold">Assistant</h1>
          {session && <StatePill compact state={session.state} />}
          <span className="truncate text-[12px] text-subtle max-sm:hidden">
            {session && chat.running
              ? harnessAndModel(session)
              : settings
                ? harnessAndModel({ harness: settings.harness, model: settings.model ?? "" })
                : ""}
          </span>
        </div>
        <div role="toolbar" aria-label="Assistant actions" className="flex shrink-0 items-center gap-1.5">
          <AssistantActions projectId={projectId} chat={chat} />
          {view.data?.can_manage && (
            <Link
              to="/p/$projectId/settings"
              params={{ projectId }}
              hash="assistant"
              aria-label="Assistant settings"
              title="Assistant settings"
              className="flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg"
            >
              <Settings2 size={16} aria-hidden="true" />
            </Link>
          )}
        </div>
      </header>

      {/* Beside the workflow editor, the editor shows it. */}
      {view.data?.proposal && !onWorkflowPage && (
        <div className="px-3 pt-3 sm:px-5">
          <WorkflowProposalCard
            key={view.data.proposal.created_at}
            projectId={projectId}
            proposal={view.data.proposal}
            canApply={view.data.can_manage}
            collapsible
          />
        </div>
      )}

      {view.data?.market_proposal && (
        <div className="px-3 pt-3 sm:px-5">
          <MarketProposalCard key={view.data.market_proposal.created_at} projectId={projectId} proposal={view.data.market_proposal} />
        </div>
      )}


      {beside.map((v) => (
        <BesideTheAssistant key={`${v.plugin}/${v.view.id}`} view={v} projectId={projectId} />
      ))}

      <AssistantChat projectId={projectId} chat={chat} className="flex-1" />
    </div>
  );
}

/** A plugin's view above the conversation (a proposal of its own), while its badge says it has something to show. */
function BesideTheAssistant({ view, projectId }: { view: PluginView; projectId: string }) {
  if (usePluginBadge(view, projectId) <= 0) return null;

  return (
    <div className="flex max-h-[35vh] shrink-0 items-start gap-1 overflow-y-auto border-b border-line px-3 py-3 sm:px-5">
      <PluginFrame view={view} projectId={projectId} fit className="min-w-0 flex-1" />
      <PluginAbout view={view} />
    </div>
  );
}
