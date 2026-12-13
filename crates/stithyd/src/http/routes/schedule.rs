//! Schedules in words, with their next times, for the forms that take one.

use axum::Json;
use axum::extract::{Query, State};
use jiff::Zoned;
use serde::{Deserialize, Serialize};
use stithy_core::Schedule;
use stithy_core::schedule::{time_zone, zone_name};
use ts_rs::TS;

use crate::http::AppState;
use crate::http::session::CurrentUser;

/// How many next times a preview shows.
const NEXT: usize = 3;

#[derive(Deserialize)]
pub(super) struct PreviewQuery {
    cron: String,
}

/// A schedule checked: in words with its next times, or what's wrong with it.
#[derive(Debug, Serialize, TS)]
pub struct SchedulePreview {
    /// Why it isn't a schedule, if it isn't.
    pub error: Option<String>,
    /// In words, e.g. "Weekdays at 09:00".
    pub describe: Option<String>,
    /// Its next times in the server's time zone, as RFC 3339 with the offset.
    pub next: Vec<String>,
    /// The server's time zone, e.g. `Europe/Berlin`.
    pub zone: String,
}

pub(super) async fn preview(
    State(state): State<AppState>,
    _: CurrentUser,
    Query(q): Query<PreviewQuery>,
) -> Json<SchedulePreview> {
    let zone = time_zone(state.config().time_zone.as_deref()).unwrap_or_else(|_| jiff::tz::TimeZone::system());
    let name = zone_name(&zone);
    Json(match Schedule::parse(&q.cron) {
        Ok(schedule) => SchedulePreview {
            error: None,
            describe: Some(schedule.describe()),
            next: schedule
                .next_n(&Zoned::now().with_time_zone(zone), NEXT)
                .iter()
                .map(|z| z.timestamp().display_with_offset(z.offset()).to_string())
                .collect(),
            zone: name,
        },
        Err(error) => SchedulePreview {
            error: Some(error),
            describe: None,
            next: Vec::new(),
            zone: name,
        },
    })
}
