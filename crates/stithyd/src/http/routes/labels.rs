//! Where the server's models run, which decides the sensitivity labels they
//! may read (see `services::labels`).

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use ts_rs::TS;

use crate::http::AppState;
use crate::http::session::CurrentUser;
use crate::services::labels::{LabelPolicy, ModelPlace};

/// Where the server's models run, from its config.
#[derive(Serialize, TS)]
pub(super) struct ModelLocations {
    locations: Vec<ModelPlace>,
}

pub(super) async fn model_locations(State(state): State<AppState>, _: CurrentUser) -> Json<ModelLocations> {
    Json(ModelLocations {
        locations: state.engine().labels().places(),
    })
}

/// The organisation's label policy in force (`[label_policy]`), for the UI.
pub(super) async fn label_policy(State(state): State<AppState>, _: CurrentUser) -> Json<LabelPolicy> {
    Json(state.engine().labels().policy())
}
