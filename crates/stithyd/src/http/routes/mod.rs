mod acp_agents;
mod agent;
mod assistant;
mod auth;
#[cfg(test)]
mod bindings;
mod collections;
mod config;
pub mod escalation;
mod groups;
pub(crate) mod hooks;
mod imports;
mod labels;
mod library;
mod marketplace;
mod notifications;
pub mod own_plugins;
mod page_sites;
pub mod plugin_policy;
pub(crate) mod plugins;
mod prices;
mod projects;
mod push;
mod review;
pub mod runners;
mod schedule;
mod sessions;
mod tasks;
mod team_library;
mod templates;
mod tutorial;
mod uploads;
pub mod user_admin;
pub mod users;
mod ws;

use axum::extract::State;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};

pub(crate) use plugins::dev_view_file as plugin_dev_view_file;
pub(crate) use plugins::sdk_file as plugin_sdk_file;
pub(crate) use plugins::sdk_text as plugin_sdk_text;
pub(crate) use plugins::view_file as plugin_view_file;
pub use plugins::{grant_words as plugin_grant_words, manager as plugin_manager};
use serde::Serialize;
use ts_rs::TS;

use super::AppState;
use super::session::CurrentUser;

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/system", get(system))
        .route("/schedule/preview", get(schedule::preview))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me).patch(users::update_account))
        .route("/auth/password", post(users::change_password))
        .route("/users", get(users::list))
        .route("/avatars", get(users::avatar_list))
        .route("/users/{id}/avatar", get(users::avatar))
        .route(
            "/auth/me/avatar",
            axum::routing::put(users::set_avatar)
                .delete(users::remove_avatar)
                // Room above the limit, so a picture too big gets the limit's message.
                .layer(axum::extract::DefaultBodyLimit::max(
                    crate::services::avatars::MAX_AVATAR_BYTES * 2,
                )),
        )
        .route("/prices", get(prices::get_prices))
        .route("/model-locations", get(labels::model_locations))
        .route("/label-policy", get(labels::label_policy))
        .route("/events", get(ws::events))
        .route("/harnesses", get(sessions::harnesses))
        .route("/harness-catalog", get(sessions::harness_catalog))
        .route("/flow-kinds", get(sessions::flow_kinds))
        .route(
            "/plugins",
            get(plugins::list)
                .post(plugins::install)
                .layer(axum::extract::DefaultBodyLimit::max(plugins::MAX_PACKAGE)),
        )
        .route("/marketplace", get(marketplace::list))
        .route("/marketplace/refresh", post(marketplace::refresh))
        .route("/marketplace/install", post(marketplace::install))
        .route("/marketplace/add", post(marketplace::add))
        .route("/marketplace/add-for-people", post(marketplace::add_for_people))
        .route("/plugins/{id}/skip", post(marketplace::skip))
        .route("/plugins/{id}/back", post(marketplace::back))
        .route("/plugins/{id}/removal", get(plugins::removal))
        .route("/plugins/access", get(plugins::access))
        .route("/agent-tools", get(plugins::agent_tools))
        .route("/plugin-views", get(plugins::plugin_views))
        .route("/plugins/{id}/bridge", post(plugins::bridge))
        .route("/plugins/{id}/call", post(plugins::call_view))
        .route("/plugin-delegations", get(plugins::delegations))
        .route("/plugins/{id}/delegation", put(plugins::delegate))
        .route("/plugins/failing-connections", get(plugins::failing_connections))
        .route("/plugins/{id}", axum::routing::delete(plugins::remove))
        .route("/plugins/{id}/grant", put(plugins::grant))
        .route("/plugins/{id}/enabled", put(plugins::enable))
        .route("/plugins/{id}/projects", put(plugins::projects))
        .route("/plugins/{id}/log", get(plugins::log))
        .route("/harnesses/{harness}/models", get(sessions::models))
        .route("/agents", get(sessions::active))
        .route("/push/key", get(push::key))
        .route("/push/subscriptions", post(push::subscribe).delete(push::unsubscribe))
        .route("/push/test", post(push::test))
        .route("/notifications", get(notifications::get).put(notifications::save))
        .route("/notifications/test-email", post(notifications::test_email))
        .route("/inbox", get(notifications::inbox))
        .route("/inbox/read", post(notifications::mark_read))
        .route("/notifications/channels/{id}/test", post(notifications::test_channel))
        .route(
            "/prefs/{name}",
            get(sessions::get_pref)
                .put(sessions::set_pref)
                .patch(sessions::patch_pref),
        )
        .route("/profiles", get(config::list_profiles).post(config::create_profile))
        .route(
            "/profiles/{profile}",
            put(config::update_profile).delete(config::delete_profile),
        )
        .route("/library", get(library::list).post(library::create))
        .route("/library/{item}", put(library::update).delete(library::remove))
        .route("/plugin-collections", get(collections::list).post(collections::create))
        .route(
            "/plugin-collections/{id}",
            get(collections::get).delete(collections::remove),
        )
        .route("/plugin-collections/{id}/remote", post(collections::connect))
        .route("/plugin-collections/{id}/plugins", post(collections::new_plugin))
        .route(
            "/plugin-collections/{id}/plugins/{plugin}/sessions",
            get(collections::sessions).post(collections::start_session),
        )
        .route(
            "/plugin-collections/{id}/plugins/{plugin}/develop",
            put(collections::develop).delete(collections::stop_developing),
        )
        .route(
            "/plugin-collections/{id}/plugins/{plugin}/trial",
            put(collections::try_on_server).delete(collections::stop_trying),
        )
        .route(
            "/plugin-collections/{id}/plugins/{plugin}/release",
            post(collections::release),
        )
        .route("/templates", get(templates::list).post(templates::create))
        .route("/templates/import", post(templates::import))
        .route("/templates/{id}", put(templates::change).delete(templates::remove))
        .route("/templates/{id}/use", post(templates::use_entry))
        .route("/templates/{id}/export", get(templates::export))
        .route("/fs/dirs", get(projects::list_dirs))
        .route("/projects", get(projects::list).post(projects::add))
        .route("/projects/overview", get(projects::overview))
        .route("/projects/{project}", delete(projects::remove))
        .route("/tutorial", post(tutorial::create))
        .route(
            "/projects/{project}/tutorial",
            get(tutorial::facts).delete(tutorial::remove),
        )
        .route(
            "/projects/{project}/sandbox",
            get(projects::sandbox).put(projects::set_sandbox),
        )
        .route(
            "/projects/{project}/worktrees",
            get(projects::worktrees).post(projects::create_worktree),
        )
        .route("/projects/{project}/worktrees/sync", post(projects::sync_worktrees))
        .route("/projects/{project}/review-drafts", get(review::drafts))
        .route("/projects/{project}/worktrees/{worktree}/changes", get(review::changes))
        .route("/projects/{project}/worktrees/{worktree}/diff", get(review::diff))
        .route(
            "/projects/{project}/worktrees/{worktree}/commits/{commit}",
            get(review::commit_changes),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}/comments/{comment}/diff",
            get(review::comment_diff),
        )
        .route("/projects/{project}/worktrees/{worktree}/files", get(review::files))
        .route("/projects/{project}/worktrees/{worktree}/paths", get(review::paths))
        .route("/projects/{project}/worktrees/{worktree}/file", get(review::file))
        .route(
            "/projects/{project}/worktrees/{worktree}/comments",
            get(review::comments).post(review::add_comment),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}/comments/send",
            post(review::send),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}/comments/{comment}",
            axum::routing::patch(review::edit_comment).delete(review::delete_comment),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}/comments/{comment}/replies",
            post(review::reply),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}/comments/{comment}/resolve",
            post(review::resolve).delete(review::reopen),
        )
        .route(
            "/projects/{project}/worktrees/{worktree}",
            delete(projects::remove_worktree),
        )
        .route(
            "/projects/{project}/sessions",
            get(sessions::list).post(sessions::start),
        )
        .route(
            "/sessions/{session}",
            get(sessions::get).patch(sessions::rename).delete(sessions::delete),
        )
        .route("/sessions/{session}/resume", post(sessions::resume))
        .route("/sessions/{session}/fork", post(sessions::fork))
        .route("/sessions/{session}/stop", post(sessions::stop))
        .route("/sessions/{session}/resume_at", delete(sessions::cancel_resume))
        .route("/sessions/{session}/prompt", post(sessions::prompt))
        .route("/sessions/{session}/permission", post(sessions::permission))
        .route("/sessions/{session}/answer", post(sessions::answer_questions))
        .route("/sessions/{session}/cancel", post(sessions::cancel))
        .route("/sessions/{session}/mode", post(sessions::set_mode))
        .route("/sessions/{session}/terminal", get(ws::terminal))
        .route("/tasks/{task}/terminals/{terminal}/ws", get(ws::task_terminal))
        .route("/sessions/{session}/chat", get(sessions::chat))
        .route(
            "/sessions/{session}/chat/images/{entry}/{index}",
            get(sessions::chat_image),
        )
        .route(
            "/projects/{project}/uploads",
            post(uploads::upload).layer(axum::extract::DefaultBodyLimit::max(uploads::BODY_LIMIT)),
        )
        .route("/uploads/{upload}", delete(uploads::remove))
        .route("/hooks/{session}", post(hooks::receive))
        .route(
            "/plugins/{id}/hooks/{name}",
            axum::routing::any(plugins::plugin_webhook)
                .layer(axum::extract::DefaultBodyLimit::max(plugins::HOOK_LIMIT)),
        )
        .route(
            "/plugins/{id}/hooks/{name}/{*rest}",
            axum::routing::any(plugins::plugin_webhook)
                .layer(axum::extract::DefaultBodyLimit::max(plugins::HOOK_LIMIT)),
        )
        .route(
            "/hooks/connections/{source}",
            post(imports::webhook).layer(axum::extract::DefaultBodyLimit::max(imports::WEBHOOK_LIMIT)),
        )
        .route("/agent/{session}/tools", get(agent::list_tools))
        .route("/agent/{session}/mode", get(agent::mode_request))
        .route("/agent/{session}/answer", get(agent::answer))
        .route("/agent/{session}/tools/{tool}", post(agent::call_tool))
        .route("/workflow-blocks", get(tasks::blocks))
        .route("/workflow-compose", post(tasks::compose))
        .route("/workflow-add-block", post(tasks::add_block))
        .route("/workflow-remove-states", post(tasks::remove_states))
        .route("/workflow-skip", post(tasks::set_skip))
        .route(
            "/projects/{project}/workflow",
            get(tasks::get_workflow).put(tasks::set_workflow),
        )
        .route(
            "/projects/{project}/workflows",
            get(tasks::list_workflows).post(tasks::add_workflow),
        )
        .route("/projects/{project}/workflows/order", put(tasks::reorder_workflows))
        .route(
            "/projects/{project}/workflows/{workflow}",
            delete(tasks::delete_workflow),
        )
        .route(
            "/projects/{project}/workflows/{workflow}/default",
            post(tasks::set_default_workflow),
        )
        .route("/projects/{project}/board", get(tasks::board))
        .route(
            "/projects/{project}/assistant",
            get(assistant::get).post(assistant::start),
        )
        .route("/projects/{project}/assistant/settings", put(assistant::set_settings))
        .route(
            "/projects/{project}/assistant/proposal",
            post(assistant::apply).delete(assistant::discard),
        )
        .route("/projects/{project}/assistant/proposal/reply", post(assistant::reply))
        .route(
            "/projects/{project}/assistant/market-proposal/close",
            post(assistant::close_market_proposal),
        )
        .route(
            "/projects/{project}/workflow-proposal",
            post(assistant::propose_workflow),
        )
        .route("/projects/{project}/usage", get(assistant::usage))
        .route("/projects/{project}/imports", get(imports::list).post(imports::create))
        .route("/projects/{project}/imports/test", post(imports::test))
        .route(
            "/imports/{source}",
            axum::routing::patch(imports::update).delete(imports::delete),
        )
        .route("/imports/{source}/sync", post(imports::sync))
        .route("/imports/{source}/webhook", get(imports::webhook_info))
        .route("/imports/{source}/people", get(imports::people))
        .route("/imports/{source}/people/{person}", put(imports::map_person))
        .route("/tasks/{task}/upstream", get(imports::upstream).post(imports::settle))
        .route("/tasks/{task}/links", post(imports::add_link))
        .route("/tasks/{task}/links/{link}", delete(imports::remove_link))
        .route("/projects/{project}/tasks", post(tasks::create))
        .route("/projects/{project}/labels/remove", post(tasks::remove_label))
        .route(
            "/tasks/{task}",
            get(tasks::get).patch(tasks::update).delete(tasks::delete),
        )
        .route("/tasks/{task}/move", post(tasks::move_task))
        .route("/tasks/{task}/workflow", post(tasks::switch_workflow))
        .route("/tasks/{task}/assignee", put(tasks::assign))
        .route("/projects/{project}/people", get(tasks::list_people))
        .route("/tasks/{task}/worktree", put(tasks::set_worktree))
        .route("/tasks/{task}/buttons/{button}", post(tasks::press))
        .route("/tasks/{task}/commands/{run}/stop", post(tasks::stop_command))
        .route("/tasks/{task}/terminals", post(tasks::open_terminal))
        .route("/tasks/{task}/terminals/{terminal}", get(tasks::get_terminal))
        .route("/tasks/{task}/terminals/{terminal}/close", post(tasks::close_terminal))
        .route("/tasks/{task}/events", get(tasks::events))
        .route("/tasks/{task}/rounds", get(tasks::rounds))
        .route("/tasks/{task}/story", get(tasks::story))
        .route("/tasks/{task}/seen", post(tasks::seen))
        .route("/tasks/{task}/moment", get(tasks::moment))
        .route("/tasks/{task}/outputs", get(tasks::outputs))
        .route(
            "/tasks/{task}/outputs/{output}",
            get(tasks::output_content).delete(tasks::delete_output),
        )
        .route("/tasks/{task}/snapshots/{snapshot}/since", get(tasks::changes_since))
        .route("/tasks/{task}/snapshots/{snapshot}/diff", get(tasks::snapshot_diff))
        .route("/tasks/{task}/usage", get(tasks::usage))
        .route("/tasks/{task}/holds", get(tasks::holds))
        .route("/tasks/{task}/pr-comments", get(tasks::pr_comments))
        .route("/tasks/{task}/pr-comments/{comment}", patch(tasks::decide_pr_comment))
        .route("/tasks/{task}/pull-request/check", post(tasks::check_pull_request))
        .route("/tasks/{task}/ticket/sync", post(tasks::sync_ticket))
        .route("/tasks/{task}/notes", post(tasks::add_note))
        .route("/tasks/{task}/answer", post(tasks::answer))
        .route("/tasks/{task}/assistant", get(assistant::on_task))
        .route("/tasks/{task}/assistant/messages", post(assistant::task_message))
        .route("/tasks/{task}/assistant/new", post(assistant::task_restart))
        .route(
            "/projects/{project}/page-sites",
            get(page_sites::page_sites).post(page_sites::add_page_site),
        )
        .route(
            "/projects/{project}/page-sites/{site}",
            delete(page_sites::delete_page_site),
        )
        .route("/tasks/{task}/files", get(tasks::files).post(tasks::add_files))
        .route("/tasks/{task}/files/{file}/label", put(tasks::label_file))
        .route(
            "/tasks/{task}/files/{file}",
            get(tasks::get_file).delete(tasks::delete_file),
        )
        .route(
            "/tasks/{task}/documents/{name}",
            get(tasks::get_document).put(tasks::set_document),
        )
        .route(
            "/tasks/{task}/sessions",
            get(tasks::sessions).post(tasks::start_session),
        )
        .merge(user_admin::routes())
        .merge(runners::routes())
        .merge(groups::routes())
        .merge(own_plugins::routes())
        .merge(plugin_policy::routes())
        .merge(acp_agents::routes())
        .merge(team_library::routes())
        .merge(escalation::routes())
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[derive(Serialize, TS)]
#[ts(rename = "SystemInfo")]
struct System {
    version: &'static str,
    /// The plugin interface this Stithy offers (`0.1`): before 1.0, plugins
    /// made for this very minor version run here.
    plugin_interface: String,
    /// More than one person signs in here: what is about other people
    /// (assigning, who started an agent) shows only then.
    multi_user: bool,
    sandbox: Sandbox,
    /// Every tracker there is a plugin for: what links to them are called.
    trackers: Vec<stithy_core::TrackerInfo>,
}

#[derive(Serialize, TS)]
struct Sandbox {
    /// Agents are sandboxed unless a project or agent turns it off.
    enabled: bool,
    /// Agents that can't be sandboxed don't start.
    required: bool,
}

/// Whether more than one person signs in: enabled, not a service account.
pub(crate) async fn multi_user(state: &AppState) -> Result<bool, crate::http::ApiError> {
    let mut people = 0;
    for user in state.store().users().list().await? {
        if !user.disabled && !user.service {
            people += 1;
            if people > 1 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// What the daemon runs on, for the settings page.
async fn system(State(state): State<AppState>, _: CurrentUser) -> Result<Json<System>, crate::http::ApiError> {
    Ok(Json(System {
        version: env!("CARGO_PKG_VERSION"),
        plugin_interface: format!(
            "{}.{}",
            stithy_core::catalog::INTERFACE_MAJOR,
            stithy_core::catalog::INTERFACE_MINOR
        ),
        multi_user: multi_user(&state).await?,
        trackers: state.imports().trackers(),
        sandbox: Sandbox {
            enabled: state.config().sandbox.enabled,
            required: state.config().sandbox.required,
        },
    }))
}
