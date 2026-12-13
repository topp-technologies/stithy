//! Sensitivity labels: which models may read what, by where they run.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Who may read something (a file, a plugin's entry), by where the model
/// that reads it runs (a person in the project reads it all). Ordered from
/// open to closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    /// Could be published.
    Public,
    /// The company's, not secret.
    #[default]
    Internal,
    /// Only for models that run on the company's own machines.
    Confidential,
    /// Only for models on the machine Stithy runs on.
    Restricted,
}

impl Label {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Restricted => "restricted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "public" => Self::Public,
            "internal" => Self::Internal,
            "confidential" => Self::Confidential,
            "restricted" => Self::Restricted,
            _ => return None,
        })
    }
}

/// Where a model runs, which decides the labels it may read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ModelLocation {
    /// A provider's service on the internet. What Stithy assumes when it isn't told.
    #[default]
    Cloud,
    /// The company's own servers.
    OnPrem,
    /// The machine Stithy runs on.
    Local,
}

impl ModelLocation {
    /// The most closed label a model here may read.
    pub fn reads_up_to(self) -> Label {
        match self {
            Self::Cloud => Label::Internal,
            Self::OnPrem => Label::Confidential,
            Self::Local => Label::Restricted,
        }
    }
}
