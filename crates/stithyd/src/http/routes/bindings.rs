//! The API's TypeScript types for the web UI, generated from the Rust types
//! into `web/src/gen`. The test fails when the files are out of date;
//! `STITHY_WRITE_BINDINGS=1 cargo test -p stithyd bindings` rewrites them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use stithy_core::{
    AgentSession, ChatItem, DiffSide, Event, HarnessInfo, ImportSource, ModelInfo, Profile, ProfileSpec, Project,
    ReviewComment, Step, Task, TaskDocument, TaskEvent, Workflow, Worktree,
};
use ts_rs::{Config, TS};

use crate::services::review::{Changes, DirEntry, FileContent, FileDiff, KeptDiff};
use crate::services::{
    AgentOverride, Chat, DirListing, LibraryInput, LibraryItemView, ProjectView, SourceInput, TaskFileView, UploadView,
    WorktreeChoice, WorktreeView,
};

/// Writes the types the web UI uses, with everything they refer to, into `dir`.
fn export(dir: &Path) -> Result<(), ts_rs::ExportError> {
    // Timestamps and counts are plain numbers in JSON.
    let cfg = Config::new().with_large_int("number").with_out_dir(dir);
    macro_rules! export {
        ($($ty:ty),* $(,)?) => { $(<$ty>::export_all(&cfg)?;)* };
    }
    export!(
        // Users, projects, worktrees
        super::auth::SessionInfo,
        super::notifications::Inbox,
        super::notifications::MarkRead,
        super::users::UserView,
        super::System,
        super::schedule::SchedulePreview,
        // Spending caps and health
        crate::services::holds::TaskHold,
        super::prices::Prices,
        // A workflow node's kinds, as the editor lists them.
        Step,
        Project,
        ProjectView,
        Worktree,
        WorktreeView,
        DirListing,
        super::projects::Overview,
        // Sessions
        AgentSession,
        crate::services::TaskUsage,
        super::sessions::SessionList,
        super::sessions::SessionDetail,
        super::sessions::ActiveAgent,
        HarnessInfo,
        super::sessions::HarnessListing,
        stithy_core::HarnessDescriptor,
        stithy_core::acp_agent::AcpAgent,
        stithy_core::acp_agent::AcpAgentInput,
        stithy_core::flow::KindInfo,
        stithy_core::flow::MoveRefusal,
        stithy_core::plugin::PluginInfo,
        stithy_core::plugin::AgentToolGroup,
        stithy_core::plugin::PluginView,
        stithy_core::plugin::PluginUse,
        stithy_core::plugin::PluginLogLine,
        stithy_core::flow::Flow,
        ModelInfo,
        Chat,
        ChatItem,
        UploadView,
        // Tasks and workflows
        Task,
        super::tasks::Board,
        super::tasks::Person,
        super::labels::ModelLocations,
        super::page_sites::PageSiteSaved,
        crate::services::PageSiteView,
        crate::services::PageSiteInput,
        crate::services::PageSites,
        crate::services::PagesProvider,
        stithy_core::PagesInfo,
        crate::services::labels::ModelPlace,
        stithy_core::Label,
        stithy_core::ModelLocation,
        super::assistant::AssistantView,
        super::assistant::MarketProposalClose,
        super::assistant::StartAssistant,
        crate::services::TaskAssistantView,
        super::assistant::UsageGroup,
        super::assistant::ProposeWorkflow,
        super::assistant::ProposalReply,
        super::assistant::ApplyProposal,
        super::tasks::RemoveLabel,
        super::tasks::LabelRemoved,
        super::assistant::TaskAssistantMessage,
        super::tasks::TaskDetail,
        super::tasks::TaskTerminalView,
        stithy_core::PrComment,
        crate::services::CommentDecision,
        super::tasks::PullRequestCheck,
        TaskDocument,
        TaskEvent,
        TaskFileView,
        Workflow,
        stithy_core::BlockInfo,
        stithy_core::BlockResult,
        stithy_core::Composition,
        super::tasks::AddBlock,
        super::tasks::RemoveStates,
        super::tasks::SetSkip,
        WorktreeChoice,
        AgentOverride,
        crate::services::RoundView,
        stithy_core::Story,
        crate::services::snapshots::Moment,
        stithy_core::TaskOutput,
        stithy_core::ProjectWorkflow,
        stithy_core::ProjectSandbox,
        stithy_core::Unsandboxed,
        crate::services::tutorial::TutorialFacts,
        // The library of templates and blocks
        crate::services::templates::LibrarySaved,
        crate::services::templates::Save,
        crate::services::templates::Change,
        crate::services::templates::Use,
        crate::services::templates::Import,
        // The library
        stithy_core::AgentSpec,
        LibraryItemView,
        LibraryInput,
        ImportSource,
        SourceInput,
        super::imports::Sources,
        super::imports::Webhook,
        super::plugins::TrackerFailing,
        super::plugins::PluginAccess,
        super::plugins::RemoveQuery,
        stithy_core::plugin::RemovalReport,
        stithy_core::plugin::RemovedPart,
        stithy_core::plugin::Effect,
        stithy_core::plugin::PartUse,
        super::marketplace::Marketplace,
        super::marketplace::InstallRequest,
        super::marketplace::AddForPeople,
        super::marketplace::SkipRequest,
        super::marketplace::AddRequest,
        super::marketplace::Added,
        crate::services::catalogs::CatalogInfo,
        stithy_core::catalog::Offer,
        stithy_core::catalog::Update,
        stithy_core::catalog::Wait,
        stithy_core::catalog::CatalogEntry,
        stithy_core::catalog::CatalogVersion,
        stithy_core::catalog::EntryKind,
        crate::services::collections::CollectionView,
        super::collections::NewCollection,
        super::collections::Remote,
        crate::services::collections::CollectionTrial,
        crate::services::collections::release::Release,
        crate::services::collections::release::Released,
        super::collections::NewPlugin,
        super::collections::MadePlugin,
        super::collections::PluginSessions,
        super::collections::StartSession,
        super::plugins::BridgeCall,
        super::plugins::ViewCall,
        super::plugins::Delegation,
        super::plugins::DelegationBody,
        super::imports::MapPerson,
        super::imports::Settle,
        stithy_core::ImportPerson,
        stithy_core::TaskComment,
        crate::services::Upstream,
        // Review and files
        Changes,
        FileDiff,
        KeptDiff,
        DirEntry,
        FileContent,
        DiffSide,
        ReviewComment,
        stithy_core::ReviewReply,
        stithy_core::ReplyKind,
        // Profiles
        ProfileSpec,
        Profile,
        // Notifications
        super::notifications::NotificationSettings,
        super::notifications::SaveNotifications,
        super::notifications::TestEmail,
        super::notifications::ChannelView,
        crate::services::ChannelSent,
        // Live updates
        Event,
        // People's runners
        crate::runner::hub::RunnerInfo,
        super::runners::PairingCode,
        super::sessions::Machine,
        // Several people: users, groups, members, escalation
        super::user_admin::MemberList,
        super::escalation::ProjectEscalation,
        super::groups::GroupView,
        super::groups::Save,
        // The team library
        super::team_library::TeamEntrySaved,
        super::team_library::Save,
        super::team_library::EntryFile,
        super::team_library::Import,
        super::team_library::Change,
        super::team_library::UpdatesQuery,
        super::team_library::TeamUpdate,
        super::team_library::UpdateRequest,
        super::team_library::ItemSave,
        super::team_library::ItemUse,
        super::team_library::ItemAdded,
        super::team_library::ItemCategory,
        // Knowledge governance
        crate::services::labels::LabelPolicy,
        // People's own plugins, plugin managers, the plugin policy
        super::own_plugins::MyPlugins,
        super::own_plugins::UseSave,
        super::own_plugins::PluginManagers,
        super::own_plugins::ManagersChange,
        super::own_plugins::PeoplesPlugin,
        super::own_plugins::ShareSave,
        super::own_plugins::PluginGroups,
        super::plugin_policy::PluginPolicy,
        super::plugin_policy::PolicySaved,
        super::plugin_policy::PluginAudit,
    );
    Ok(())
}

fn read_dir(dir: &Path) -> BTreeMap<String, String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "ts"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read_to_string(&p).unwrap(),
            )
        })
        .collect()
}

/// Every type in one module, without the files' imports of each other.
fn sdk_bundle(files: &std::collections::BTreeMap<String, String>) -> String {
    let mut out = String::from(
        "// SPDX-License-Identifier: MIT OR Apache-2.0 (Copyright 2026 Thomas Topp)\n\
         // Stithy's API types for plugin views, generated from the server's (web/src/gen).\n\
         // import type { Task, Board } from \"./stithy-api\"; after saving it as stithy-api.d.ts.\n",
    );
    for content in files.values() {
        out.push('\n');
        for line in content.lines() {
            if line.starts_with("import type ") || line.starts_with("// This file was generated") {
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[test]
fn bindings() {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src");
    if !web.exists() {
        // Builds from a source tree without the web UI (the Nix package).
        return;
    }
    let target = web.join("gen");
    let fresh = tempfile::tempdir().unwrap();
    export(fresh.path()).unwrap();
    let mut want = read_dir(fresh.path());
    let index: String = want
        .keys()
        .map(|name| format!("export type * from \"./{}\";\n", name.trim_end_matches(".ts")))
        .collect();
    // The same types in one file, for plugin views (`/plugin-sdk/api.d.ts`).
    let bundle_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http/routes/plugin_sdk/api.d.ts");
    let bundle = sdk_bundle(&want);
    want.insert("index.ts".into(), index);

    if std::env::var_os("STITHY_WRITE_BINDINGS").is_some() {
        let _ = fs::remove_dir_all(&target);
        fs::create_dir_all(&target).unwrap();
        for (name, content) in &want {
            fs::write(target.join(name), content).unwrap();
        }
        fs::write(&bundle_path, bundle).unwrap();
        return;
    }
    assert!(
        fs::read_to_string(&bundle_path).ok().as_deref() == Some(bundle.as_str()),
        "plugin_sdk/api.d.ts is out of date; run `STITHY_WRITE_BINDINGS=1 cargo test -p stithyd bindings`"
    );
    let have = read_dir(&target);
    let stale: BTreeSet<&str> = want
        .keys()
        .chain(have.keys())
        .filter(|name| want.get(*name) != have.get(*name))
        .map(String::as_str)
        .collect();
    assert!(
        stale.is_empty(),
        "web/src/gen is out of date ({stale:?}); run `STITHY_WRITE_BINDINGS=1 cargo test -p stithyd bindings`"
    );
}
