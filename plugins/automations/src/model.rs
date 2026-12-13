//! What the plugin keeps, as its tables hold it.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use stithy_core::flow::Flow;

use crate::{Res, find, find_by, one};

/// A column that may be null: its default then.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// What a trigger keeps of what it saw, by node id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TriggerStates {
    #[serde(default)]
    pub nodes: BTreeMap<String, TriggerState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerState {
    /// A webhook's token, as its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_hash: Option<String>,
    /// A push trigger's branch head when last looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// When a schedule last fired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired_at: Option<i64>,
    /// A checks trigger's outcome ("passed", "failed") for `head`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    /// A tag trigger's matching tags when last looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// When a checks trigger last asked the forge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polled_at: Option<i64>,
}

/// An automation as it is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stored {
    #[serde(default)]
    pub id: String,
    pub project: String,
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub enabled: bool,
    pub flow: Flow,
    #[serde(default, deserialize_with = "or_default")]
    pub states: TriggerStates,
    /// What a build adds (whom it runs as, asking first, a budget): its hooks read it.
    #[serde(default, deserialize_with = "or_default")]
    pub options: Value,
    /// The person who made it (an id).
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Stored {
    pub fn get(id: &str) -> Res<Option<Self>> {
        one("automations", &json!({"id": id}))?.map(parse).transpose()
    }

    pub fn of_project(project: &str) -> Res<Vec<Self>> {
        find_by("automations", &json!({"project": project}), Some("name"), None)?
            .into_iter()
            .map(parse)
            .collect()
    }

    pub fn enabled() -> Res<Vec<Self>> {
        find("automations", &json!({"enabled": true}))?
            .into_iter()
            .map(parse)
            .collect()
    }

    /// What its hooks are told of it.
    pub fn brief(&self) -> Value {
        json!({"id": self.id, "name": self.name, "options": self.options, "created_by": self.created_by})
    }

    pub fn save_states(&self) -> Res<()> {
        crate::bindings::stithy::plugin::tables::update(
            "automations",
            &json!({"id": self.id}).to_string(),
            &json!({"states": self.states}).to_string(),
        )?;
        Ok(())
    }
}

fn parse<T: for<'de> Deserialize<'de>>(row: Value) -> Res<T> {
    serde_json::from_value(row).map_err(|e| format!("a row can't be read: {e}"))
}

/// How a run went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Succeeded,
    Failed,
    /// The run before it was still running, or a build held it back.
    Skipped,
    /// It waits for someone to approve it.
    Approval,
    /// Declined, or not approved in time.
    Declined,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Approval => "approval",
            Self::Declined => "declined",
        }
    }
}

/// A run as it is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    #[serde(default)]
    pub id: String,
    pub project: String,
    pub automation: String,
    pub cause: String,
    pub state: RunState,
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub input: Option<String>,
    #[serde(default)]
    pub trigger_node: Option<String>,
    /// Who pressed Run now.
    #[serde(default)]
    pub started_by: Option<String>,
}

impl Run {
    pub fn get(id: &str) -> Res<Option<Self>> {
        one("runs", &json!({"id": id}))?.map(parse).transpose()
    }

    pub fn of(automation: &str, limit: usize) -> Res<Vec<Self>> {
        find_by(
            "runs",
            &json!({"automation": automation}),
            Some("-started_at"),
            Some(limit),
        )?
        .into_iter()
        .map(parse)
        .collect()
    }

    pub fn in_state(state: RunState) -> Res<Vec<Self>> {
        find("runs", &json!({"state": state.as_str()}))?
            .into_iter()
            .map(parse)
            .collect()
    }

    pub fn save(&self) -> Res<()> {
        let mut row = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if let Value::Object(map) = &mut row {
            map.remove("id");
        }
        crate::bindings::stithy::plugin::tables::update("runs", &json!({"id": self.id}).to_string(), &row.to_string())?;
        Ok(())
    }

    pub fn add(&mut self) -> Res<()> {
        let mut row = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        if let Value::Object(map) = &mut row {
            map.remove("id");
        }
        self.id = crate::bindings::stithy::plugin::tables::insert("runs", &row.to_string())?;
        Ok(())
    }
}

/// A step of a run: one node, run once.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    #[serde(default)]
    pub id: String,
    pub run: String,
    pub node: String,
    /// "running", or how it ended: "done", "failed", "yes", "no".
    pub state: String,
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// The host's step while it runs.
    #[serde(default)]
    pub handle: Option<String>,
}

impl Step {
    pub fn of(run: &str) -> Res<Vec<Self>> {
        find_by("steps", &json!({"run": run}), Some("started_at"), None)?
            .into_iter()
            .map(parse)
            .collect()
    }

    pub fn by_handle(handle: &str) -> Res<Option<Self>> {
        one("steps", &json!({"handle": handle}))?.map(parse).transpose()
    }

    pub fn save(&self) -> Res<()> {
        let mut row = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if let Value::Object(map) = &mut row {
            map.remove("id");
        }
        crate::bindings::stithy::plugin::tables::update(
            "steps",
            &json!({"id": self.id}).to_string(),
            &row.to_string(),
        )?;
        Ok(())
    }

    pub fn add(&mut self) -> Res<()> {
        let mut row = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        if let Value::Object(map) = &mut row {
            map.remove("id");
        }
        self.id = crate::bindings::stithy::plugin::tables::insert("steps", &row.to_string())?;
        Ok(())
    }
}
