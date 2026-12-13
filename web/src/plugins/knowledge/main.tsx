// Knowledge's views, in the knowledge plugin's frame: its page (the
// project's entries), a task's details (what was learned on it, all of it in
// a dialog) and its part of the project's settings. Built by
// vite.views.config.ts.

import "../views.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { ConfirmHost } from "../../components/Confirm";
import { connect } from "../frame";
import { KnowledgePage, TaskKnowledge, TaskKnowledgeSummary } from "./Page";
import { ownPath } from "./queries";
import { KnowledgeSettingsForm } from "./Settings";
import { EntrySharing, TeamSettings } from "./Team";

const qc = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

async function start() {
  const root = document.getElementById("root");

  if (!root) return;

  // Its own calls: the knowledge API, and the team's (`/team/<call>`).
  const stithy = await connect((path) => ownPath(path) || path.startsWith("/team/"));
  const [entry, mark] = (stithy.at ?? "").split("#");
  const projectId = stithy.project ?? "";

  // The plugin says its knowledge changed (an agent proposed, a check found a change): asked again.
  stithy.on("plugin_changed", () => void qc.invalidateQueries({ queryKey: ["knowledge"] }));

  const shown =
    stithy.view === "team" ? (
      <TeamSettings />
    ) : stithy.view === "entry" ? (
      <EntrySharing entryId={entry ?? ""} toShare={mark === "share"} />
    ) : stithy.view === "learned" ? (
      <TaskKnowledge projectId={projectId} taskId={stithy.at ?? ""} />
    ) : stithy.place === "task_details" && stithy.task ? (
      <TaskKnowledgeSummary projectId={projectId} taskId={stithy.task} />
    ) : stithy.place === "project_settings" ? (
      <KnowledgeSettingsForm projectId={projectId} />
    ) : (
      <KnowledgePage projectId={projectId} />
    );

  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        {shown}
        <ConfirmHost />
      </QueryClientProvider>
    </StrictMode>,
  );
}

void start();
