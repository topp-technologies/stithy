//! Removing a plugin: what breaks first (each part it adds, where it is
//! used, with links), then removing it with its data kept or deleted.

use stithy_core::plugin::{Effect, PartUse, RemovalReport, RemovedPart};
use stithy_core::workflow::{Step, Workflow};

use super::PluginService;
use crate::services::{ServiceError, ServiceResult};

impl PluginService {
    /// What removing it does.
    pub async fn removal_report(&self, id: &str) -> ServiceResult<RemovalReport> {
        let info = self.get(id).await?;
        let m = &info.manifest;
        let store = &self.inner.store;
        let projects = store.projects().list_all().await?;
        let mut parts = Vec::new();

        if !m.kinds.is_empty() {
            let prefix = format!("{id}/");
            let mut uses = Vec::new();
            for project in &projects {
                for stored in store.workflows().list(project.id).await? {
                    let Ok(wf) = serde_json::from_str::<Workflow>(&stored.definition) else {
                        continue;
                    };
                    let steps: Vec<String> = wf
                        .nodes
                        .iter()
                        .filter(|n| matches!(&n.step, Step::Plugin(p) if p.kind.starts_with(&prefix)))
                        .map(|n| n.label.clone().unwrap_or_else(|| n.state.clone()))
                        .collect();
                    if !steps.is_empty() {
                        uses.push(PartUse {
                            label: format!("{} · {}: {}", project.name, wf.name, steps.join(", ")),
                            link: Some(format!("/p/{}/workflow?workflow={}", project.id, stored.id)),
                        });
                    }
                }
            }
            let names: Vec<&str> = m.kinds.iter().map(|k| k.label.as_str()).collect();
            parts.push(part(
                format!("Node types: {}", names.join(", ")),
                uses,
                "These workflows' steps stop working until it is back",
                "The editor no longer offers them",
            ));
        }

        if let Some(tracker) = &m.tracker {
            let mut uses = Vec::new();
            for project in &projects {
                for source in store.imports().list_for_project(project.id).await? {
                    if source.tracker == tracker.id {
                        uses.push(PartUse {
                            label: format!("{} · imports from {}", project.name, source.name),
                            link: Some(format!("/p/{}/settings", project.id)),
                        });
                    }
                }
            }
            parts.push(part(
                format!("Tracker {}", tracker.label),
                uses,
                "These imports stop; their tasks stay",
                "Projects can no longer import from it",
            ));
        }

        let mut blocked = None;
        if let Some(harness) = &info.harness {
            let running: Vec<_> = store
                .sessions()
                .list_running()
                .await?
                .into_iter()
                .filter(|s| &s.harness == harness)
                .collect();
            if !running.is_empty() {
                blocked = Some(format!(
                    "{} of its sessions still run{}: stop them first",
                    running.len(),
                    if running.len() == 1 { "s" } else { "" }
                ));
            }
            let uses = running
                .iter()
                .map(|s| PartUse {
                    label: format!("Session #{} {}", s.number, s.title),
                    link: Some(format!("/p/{}/sessions/{}", s.project_id, s.id)),
                })
                .collect();
            parts.push(part(
                format!("Coding agent {}", m.name),
                uses,
                "These sessions are still running",
                "New sessions can't use it; past ones keep their transcripts",
            ));
        }

        for view in &m.views {
            parts.push(RemovedPart {
                name: format!("Page “{}”", view.name),
                effect: Effect::Disappears,
                says: "It goes from the menus".into(),
                uses: Vec::new(),
            });
        }

        if !m.tools.is_empty() {
            let names: Vec<&str> = m.tools.iter().map(|t| t.name.as_str()).collect();
            parts.push(RemovedPart {
                name: format!("Agent tools: {}", names.join(", ")),
                effect: Effect::Disappears,
                says: "Agents no longer have them".into(),
                uses: Vec::new(),
            });
        }

        if m.channel.is_some() {
            parts.push(RemovedPart {
                name: format!("Notification channel {}", m.name),
                effect: Effect::Disappears,
                says: "Whoever gets notifications through it no longer does".into(),
                uses: Vec::new(),
            });
        }

        let keeps_data = m.permissions.storage_kib > 0 || !m.tables.is_empty() || m.sql;
        if keeps_data {
            parts.push(RemovedPart {
                name: "What it keeps".into(),
                effect: Effect::Stays,
                says: "Kept unless you delete it: installed again, it has it back".into(),
                uses: Vec::new(),
            });
        }

        Ok(RemovalReport {
            parts,
            blocked,
            keeps_data,
        })
    }

    /// Removes it; `delete_data`: what it kept goes too, else it waits for
    /// the plugin to be installed again. A harness with running sessions
    /// isn't removed.
    pub async fn remove_with(&self, id: &str, delete_data: bool) -> ServiceResult<()> {
        let report = self.removal_report(id).await?;
        if let Some(why) = report.blocked {
            return Err(ServiceError::Conflict(why));
        }
        let info = self.get(id).await?;
        if delete_data || info.owner.is_some() {
            return self.remove(id).await;
        }
        self.inner
            .store
            .plugins()
            .mark_removed(id, jiff::Timestamp::now().as_second())
            .await?;
        self.let_go(id).await?;
        self.forget_wasm(&info.sha256).await?;
        let _ = tokio::fs::remove_dir_all(self.view_dir(id)).await;
        self.reload_all().await?;
        Ok(())
    }
}

fn part(name: String, uses: Vec<PartUse>, breaks: &str, unused: &str) -> RemovedPart {
    let effect = if uses.is_empty() {
        Effect::Disappears
    } else {
        Effect::Breaks
    };
    RemovedPart {
        name,
        effect,
        says: if uses.is_empty() { unused } else { breaks }.to_owned(),
        uses,
    }
}
