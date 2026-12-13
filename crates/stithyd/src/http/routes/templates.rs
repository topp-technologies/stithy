//! The library of workflow templates and blocks: a person's own.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use stithy_core::{BlockResult, TemplateId};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::templates::{self, Change, EntryFile, Import, LibraryEntry, LibrarySaved, Save, Use};

fn status(new: bool) -> StatusCode {
    if new { StatusCode::CREATED } else { StatusCode::OK }
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<LibraryEntry>>, ApiError> {
    Ok(Json(templates::list(&state, &current.user).await?))
}

pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<Save>,
) -> Result<(StatusCode, Json<LibrarySaved>), ApiError> {
    let (saved, new) = templates::save(&state, &current.user, req).await?;
    Ok((status(new), Json(saved)))
}

pub(super) async fn change(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    ApiJson(req): ApiJson<Change>,
) -> Result<Json<LibraryEntry>, ApiError> {
    Ok(Json(templates::change(&state, &current.user, id, req).await?))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
) -> Result<StatusCode, ApiError> {
    templates::remove(&state, &current.user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The workflow with the entry used (not saved), and what to check.
pub(super) async fn use_entry(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    ApiJson(req): ApiJson<Use>,
) -> Result<Json<BlockResult>, ApiError> {
    Ok(Json(templates::use_entry(&state, &current.user, id, req).await?))
}

pub(super) async fn export(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
) -> Result<Json<EntryFile>, ApiError> {
    Ok(Json(templates::export(&state, &current.user, id).await?))
}

pub(super) async fn import(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<Import>,
) -> Result<(StatusCode, Json<LibraryEntry>), ApiError> {
    let (entry, new) = templates::import(&state, &current.user, req).await?;
    Ok((status(new), Json(entry)))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::{Value, json};
    use stithy_core::{Origin, TemplateId, Workflow, now_unix};
    use stithy_store::Template;

    use crate::testing::*;

    fn names(list: &Value) -> Vec<&str> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn your_own_templates_and_blocks_saved_used_replaced_and_carried_as_files() {
        let (app, store) = app().await;
        let alice = login_as(&app, "alice", "correct horse battery").await;
        let source = serde_json::to_value(Workflow::pull_request_flow()).unwrap();

        // The Pull request column as a block: first only what would stay behind.
        let block = |dry: bool, replace: bool| {
            json!({ "kind": "block", "name": " PR ", "description": "Open a pull request", "workflow": source,
                    "first": "pull_request", "last": "pull_request", "dry_run": dry, "replace": replace })
        };
        let (status, body) = call(&app, &alice, "POST", "/api/templates", Some(block(true, false))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.get("entry").is_none(), "{body}");
        let (status, body) = call(&app, &alice, "POST", "/api/templates", Some(block(false, false))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let block_id = body["entry"]["id"].as_str().unwrap().to_owned();
        assert_eq!(body["entry"]["name"], "PR");
        assert_eq!(body["entry"]["columns"], json!(["Pull request"]));
        assert_eq!(
            (body["entry"]["shared"].clone(), body["entry"]["can_edit"].clone()),
            (json!(false), json!(true))
        );

        // The name is taken: refused, until it's said to replace it. The entry stays the same one.
        let (status, body) = call(&app, &alice, "POST", "/api/templates", Some(block(false, false))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body.to_string().contains("already has a block named “PR”"), "{body}");
        let (status, body) = call(&app, &alice, "POST", "/api/templates", Some(block(false, true))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["entry"]["id"], block_id.as_str());

        // A template may have a block's name.
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates",
            Some(json!({ "kind": "workflow", "name": "PR", "workflow": source })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let template_id = body["entry"]["id"].as_str().unwrap().to_owned();
        let (_, list) = call(&app, &alice, "GET", "/api/templates", None).await;
        assert_eq!(
            list.as_array()
                .unwrap()
                .iter()
                .map(|e| e["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["workflow", "block"]
        );

        // Used: the template as a workflow, the block after a column of another.
        let (status, used) = call(
            &app,
            &alice,
            "POST",
            &format!("/api/templates/{template_id}/use"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{used}");
        assert_eq!(used["workflow"]["origins"][0]["kind"], "workflow");
        let target = serde_json::to_value(Workflow::plan_build_review()).unwrap();
        let (status, r) = call(
            &app,
            &alice,
            "POST",
            &format!("/api/templates/{block_id}/use"),
            Some(json!({ "workflow": target, "after": "code_review" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{r}");
        let with_block: Workflow = serde_json::from_value(r["workflow"].clone()).unwrap();
        assert!(with_block.states.iter().any(|s| s.name == "Pull request"));
        assert!(
            with_block
                .origins
                .iter()
                .any(|o| matches!(o, Origin::Block { id, .. } if *id == block_id))
        );
        let (status, _) = call(
            &app,
            &alice,
            "POST",
            &format!("/api/templates/{block_id}/use"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "a block needs its place");

        // Renamed; a name of the same kind that's taken is refused.
        let (status, body) = call(
            &app,
            &alice,
            "PUT",
            &format!("/api/templates/{template_id}"),
            Some(json!({ "name": "PR flow", "description": "With a pull request" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            (body["name"].clone(), body["description"].clone()),
            (json!("PR flow"), json!("With a pull request"))
        );
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates",
            Some(json!({ "kind": "workflow", "name": "Other", "workflow": source })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let other_id = body["entry"]["id"].as_str().unwrap().to_owned();
        let (status, _) = call(
            &app,
            &alice,
            "PUT",
            &format!("/api/templates/{other_id}"),
            Some(json!({ "name": "PR flow" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        // As a file and back: under a new name, and in place of the entry it came from.
        let (status, file) = call(&app, &alice, "GET", &format!("/api/templates/{block_id}/export"), None).await;
        assert_eq!(status, StatusCode::OK, "{file}");
        assert_eq!(
            (
                file["stithy_team_library"].clone(),
                file["kind"].clone(),
                file["name"].clone()
            ),
            (json!(1), json!("block"), json!("PR"))
        );
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates/import",
            Some(json!({ "file": file })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates/import",
            Some(json!({ "file": file, "replace": true })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["id"], block_id.as_str());
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates/import",
            Some(json!({ "file": file, "name": "PR again" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let mut newer = file.clone();
        newer["stithy_team_library"] = json!(2);
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates/import",
            Some(json!({ "file": newer })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let mut empty = file.clone();
        empty["name"] = json!("Empty");
        empty["spec"]["states"] = json!([]);
        let (status, body) = call(
            &app,
            &alice,
            "POST",
            "/api/templates/import",
            Some(json!({ "file": empty })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        // What the team library shared stays readable: listed as shared, usable. An
        // automation of its library, and someone else's own entry, aren't shown.
        let me = store.users().list().await.unwrap().remove(0);
        let ada = store
            .users()
            .create(&stithy_core::Username::parse("ada").unwrap(), "hash", false)
            .await
            .unwrap();
        let now = now_unix();
        let shared = Template {
            id: TemplateId::new(),
            kind: "workflow".into(),
            name: "Team flow".into(),
            description: String::new(),
            version: 1,
            spec: serde_json::to_string(&Workflow::pull_request_flow()).unwrap(),
            created_by: ada.id,
            created_at: now,
            updated_at: now,
            group_id: None,
            project_id: None,
            owner_id: None,
        };
        let lib = store.templates();
        lib.create(&shared).await.unwrap();
        let theirs = Template {
            id: TemplateId::new(),
            name: "Ada's own".into(),
            owner_id: Some(ada.id),
            ..shared.clone()
        };
        lib.create(&theirs).await.unwrap();
        lib.create(&Template {
            id: TemplateId::new(),
            kind: "item".into(),
            name: "Triage".into(),
            spec: "{}".into(),
            created_by: me.id,
            ..shared.clone()
        })
        .await
        .unwrap();
        let (_, list) = call(&app, &alice, "GET", "/api/templates", None).await;
        assert_eq!(names(&list), ["Other", "PR flow", "Team flow", "PR", "PR again"]);
        let team = &list[2];
        assert_eq!(team["shared"], json!(true));
        let (status, _) = call(
            &app,
            &alice,
            "POST",
            &format!("/api/templates/{}/use", shared.id),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for path in [format!("/api/templates/{}/export", theirs.id)] {
            let (status, _) = call(&app, &alice, "GET", &path, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
        let (status, _) = call(&app, &alice, "DELETE", &format!("/api/templates/{}", theirs.id), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Removed: the workflow made from it keeps its copy.
        let (status, _) = call(&app, &alice, "DELETE", &format!("/api/templates/{block_id}"), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, list) = call(&app, &alice, "GET", "/api/templates", None).await;
        assert!(!names(&list).contains(&"PR"), "{list}");
    }
}
