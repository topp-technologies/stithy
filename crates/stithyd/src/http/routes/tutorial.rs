//! The tutorial's example project: creating it, what the user has done in it,
//! and deleting it again.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use stithy_core::{Project, ProjectId};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::tutorial::{self, TutorialFacts};

/// Creates the user's example project: the to-do app, its tasks, the
/// workflow and a reviewer agent, all run by the demo agent.
pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    // It adds a project on the server's disk, as only admins may.
    if !current.user.is_admin {
        return Err(ApiError::Forbidden(
            "only admins can add projects, the tutorial's example too",
        ));
    }
    let config = state.config();
    let base = config
        .tutorial_dir
        .clone()
        .or_else(|| stithy_core::paths::tutorial_root(&crate::runner::paths::process_env()));
    let dir = tutorial::folder(base.as_deref(), &current.user.username.to_string())?;
    if let Err(e) = tutorial::write_example(&dir).await {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        return Err(e.into());
    }
    let project = match state.projects().add_example(&current.user, &dir).await {
        Ok(project) => project,
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e.into());
        }
    };
    // Half an example project would be in the way of the next try.
    if let Err(e) = fill(&state, &current, &project).await {
        let _ = state.projects().remove(&project).await;
        let _ = tutorial::remove_folder(&project).await;
        return Err(e);
    }
    Ok((StatusCode::CREATED, Json(project)))
}

/// The example project's workflow, tasks, reviewer and demo agents.
async fn fill(state: &AppState, current: &CurrentUser, project: &Project) -> Result<(), ApiError> {
    let actor = format!("user:{}", current.user.username);
    // Before the workflow: its reviewer is the demo agent, not the example one.
    state
        .library()
        .create(&current.user, Some(project.id), tutorial::reviewer())
        .await?;
    state
        .tasks()
        .set_workflow(
            project,
            state.tasks().default_workflow(project.id).await?.id,
            &tutorial::workflow(),
            &actor,
            Some(current.user.id),
        )
        .await?;
    for (title, description) in tutorial::TASKS {
        state
            .tasks()
            .create(project, title, description, &[], None, &actor)
            .await?;
    }
    // The assistant is the demo agent too.
    let assistant = stithy_core::AssistantSettings {
        harness: stithy_core::HarnessId::DEMO,
        ..Default::default()
    };
    state.store().projects().set_assistant(project.id, &assistant).await?;
    Ok(())
}

pub(super) async fn facts(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<TutorialFacts>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(tutorial::facts(state.store(), project.id).await?))
}

/// Stops its agents, removes the project and deletes its folder.
pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    if !state.projects().is_example(project.id).await? {
        return Err(ApiError::BadRequest(
            "only the tutorial's example project can be deleted this way".into(),
        ));
    }
    let (sessions, _) = state.sessions().list(&project).await?;
    state.sessions().delete_all(&current.user, &sessions).await?;
    state.projects().remove(&project).await?;
    tutorial::remove_folder(&project).await?;
    Ok(StatusCode::NO_CONTENT)
}
