//! Items of the categories plugins add to the marketplace (`[[catalog]]`,
//! `automations/automation`): handed to their plugin to make (`catalog-item`),
//! from a catalog or the team library, and asked of it to share
//! (`catalog-export`).

use serde::Deserialize;
use serde_json::{Value, json};
use stithy_core::plugin::{CatalogCategory, PluginInfo};
use stithy_core::{ProjectId, User};

use crate::http::{ApiError, AppState};
use crate::services::ServiceError;
use crate::services::plugins::CallFor;

/// A category by its name (`<plugin>/<name>`), of a plugin the user uses.
pub async fn category(
    state: &AppState,
    user: &User,
    category: &str,
) -> Result<(PluginInfo, CatalogCategory), ApiError> {
    let Some((plugin_id, name)) = category.split_once('/') else {
        return Err(ServiceError::Invalid(format!("“{category}” names no category (<plugin>/<name>)")).into());
    };
    let info = state.plugins().used_by(plugin_id, user.id).await.map_err(|_| {
        ServiceError::Invalid(format!(
            "“{category}” is for a plugin that isn't installed here (“{plugin_id}”)"
        ))
    })?;
    let Some(spec) = info.manifest.catalog.iter().find(|c| c.name == name).cloned() else {
        return Err(ServiceError::Invalid(format!("{} has no category “{name}”", info.manifest.name)).into());
    };
    Ok((info, spec))
}

/// Who asks, as the plugin is told: their id, name, and whether they manage
/// the project (an admin where there is none).
async fn person(state: &AppState, user: &User, project: Option<ProjectId>) -> Result<Value, ApiError> {
    let manages = match project {
        Some(project) => state.projects().can_manage(user, project).await?,
        None => user.is_admin,
    };
    Ok(json!({"id": user.id, "username": user.username, "manages": manages}))
}

/// Hands `item` of `category` to its plugin, which makes it (in `project`,
/// for a category whose items go into one): the page to open, if it says.
pub async fn add(
    state: &AppState,
    user: &User,
    category: &str,
    project: Option<ProjectId>,
    name: &str,
    item: Value,
) -> Result<Option<String>, ApiError> {
    let (info, spec) = self::category(state, user, category).await?;
    let project = match (spec.project, project) {
        (true, Some(project)) => {
            state.projects().get_owned(user, project).await?;
            Some(project)
        }
        (true, None) => return Err(ServiceError::Invalid("Pick the project it goes into.".into()).into()),
        (false, _) => None,
    };
    let request = json!({
        "category": spec.name,
        "project": project,
        "name": name,
        "item": item,
        "person": person(state, user, project).await?,
    });
    let call = CallFor {
        person: Some(user.id),
        project,
        depth: 0,
    };
    let answer = state
        .plugins()
        .call_app(&info.manifest.id, "catalog-item", &request, call)
        .await
        .map_err(ServiceError::Invalid)?;
    Ok(serde_json::from_str::<Value>(&answer)
        .ok()
        .and_then(|v| v.get("link").and_then(Value::as_str).map(str::to_owned))
        .filter(|l| l.starts_with('/')))
}

/// One of a plugin's things as an item of its category, to share: what it
/// is called, in words, and the item (without what belongs to its project).
#[derive(Debug, Deserialize)]
pub struct Exported {
    pub name: String,
    #[serde(default)]
    pub summary: String,
    pub item: Value,
}

/// Asks the plugin of `category` for its thing `id` as an item, as `user`
/// (it answers only for what they see).
pub async fn export(state: &AppState, user: &User, category: &str, id: &str) -> Result<Exported, ApiError> {
    let (info, spec) = self::category(state, user, category).await?;
    let request = json!({"category": spec.name, "id": id, "person": person(state, user, None).await?});
    let call = CallFor {
        person: Some(user.id),
        project: None,
        depth: 0,
    };
    let answer = state
        .plugins()
        .call_app(&info.manifest.id, "catalog-export", &request, call)
        .await
        .map_err(ServiceError::Invalid)?;
    serde_json::from_str(&answer)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("{} answered catalog-export: {e}", info.manifest.name)))
}
