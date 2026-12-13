use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::{HarnessDescriptor, HarnessId, ProfileId, UserId};

/// A named set of launch options layered over the harness's own config when
/// a session starts: model, permission mode, thinking level, extra Claude
/// settings and a few allowlisted CLI flags.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct Profile {
    pub id: ProfileId,
    pub owner_id: UserId,
    #[serde(flatten)]
    pub spec: ProfileSpec,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The user-editable part of a [`Profile`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ProfileSpec {
    pub name: String,
    pub harness: HarnessId,
    #[serde(default)]
    pub model: Option<String>,
    /// Claude's `--permission-mode`.
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// Claude's `--effort`, pi's `--thinking`.
    #[serde(default)]
    pub thinking: Option<String>,
    /// Claude settings merged into the `--settings` JSON (Claude only).
    #[serde(default = "empty_object")]
    #[ts(type = "Record<string, unknown>")]
    pub settings: Value,
    /// Extra command-line arguments; only the harness's flags ([`HarnessDescriptor::flags`]).
    #[serde(default)]
    pub args: Vec<String>,
    /// Run in a terminal rather than as a chat, where the harness has both.
    #[serde(default)]
    pub terminal: bool,
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

/// Upper bound for the serialized settings of one profile.
const MAX_SETTINGS_BYTES: usize = 32 * 1024;

/// A value passed on the command line: one line, not mistakable for a flag.
pub(crate) fn valid_value(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 500 && !value.starts_with('-') && !value.chars().any(char::is_control)
}

impl ProfileSpec {
    /// Trims optional fields to `None` when blank and checks everything the
    /// harness would otherwise receive unvalidated. `harness` is its harness.
    pub fn normalize(mut self, harness: &HarnessDescriptor) -> Result<Self, String> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || self.name.chars().count() > 60 || self.name.chars().any(char::is_control) {
            return Err("the name must be 1–60 characters".into());
        }
        let blank = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        self.model = blank(self.model);
        self.permission_mode = blank(self.permission_mode);
        self.thinking = blank(self.thinking);
        if let Some(model) = &self.model
            && !valid_value(model)
        {
            return Err(format!("invalid model {model:?}"));
        }
        if let Some(mode) = &self.permission_mode
            && !(if self.terminal {
                harness.has_mode(mode)
            } else {
                harness.accepts_mode(mode)
            })
        {
            return Err(format!("unknown mode {mode:?} for {}", self.harness));
        }
        if let Some(level) = &self.thinking
            && !harness.has_thinking_level(level)
        {
            return Err(format!("unknown thinking level {level:?}"));
        }
        if self.settings.is_null() {
            self.settings = empty_object();
        }
        let Some(settings) = self.settings.as_object() else {
            return Err("settings must be a JSON object".into());
        };
        if !settings.is_empty() && !harness.settings {
            return Err(format!("{} takes no extra settings", harness.name));
        }
        if self.settings.to_string().len() > MAX_SETTINGS_BYTES {
            return Err("settings are too large".into());
        }
        harness.check_args(&self.args)?;
        Ok(self)
    }
}
