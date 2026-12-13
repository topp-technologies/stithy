//! The prices per model costs are counted with.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use stithy_core::usage::ModelPrice;
use ts_rs::TS;

use crate::http::AppState;
use crate::http::session::CurrentUser;

/// The prices that apply.
#[derive(Debug, Serialize, TS)]
pub struct Prices {
    /// Set in the daemon's config (`[[prices]]`); they win over the built-in ones.
    pub prices: Vec<ModelPrice>,
    /// Anthropic's API prices Stithy knows.
    pub builtin: Vec<ModelPrice>,
}

pub(crate) async fn get_prices(State(state): State<AppState>, _: CurrentUser) -> Json<Prices> {
    Json(Prices {
        prices: state.sessions().prices(),
        builtin: stithy_core::prices::table(),
    })
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::json;

    use crate::testing::*;

    #[tokio::test]
    async fn the_prices_are_shown_and_not_set_in_the_app() {
        let (app, _store, state) = app_and_state().await;
        let alice = login_as(&app, "alice", "correct horse battery").await;
        let (status, view) = call(&app, &alice, "GET", "/api/prices", None).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert_eq!(view["prices"], json!([]));
        assert!(
            view["builtin"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["model"] == "claude-haiku-4-5")
        );

        state.sessions().set_prices(vec![stithy_core::usage::ModelPrice {
            model: "us.anthropic.".into(),
            input: 3.3,
            output: 16.5,
            cache_read: None,
        }]);
        let (_, view) = call(&app, &alice, "GET", "/api/prices", None).await;
        assert_eq!(view["prices"][0]["model"], "us.anthropic.");

        let (status, _) = call(&app, &alice, "PUT", "/api/prices", Some(json!({ "prices": [] }))).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
}
