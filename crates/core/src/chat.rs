use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One entry of a conversation as the web UI renders it, read from the
/// harness's own transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatItem {
    User {
        text: String,
        ts: Option<String>,
        /// Images sent with the message, kept in the transcript.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ChatImage>,
    },
    Assistant {
        text: String,
        ts: Option<String>,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        /// One-line description, e.g. the command or file path.
        summary: Option<String>,
        #[ts(type = "unknown")]
        input: serde_json::Value,
        /// `None` while the tool runs.
        output: Option<String>,
        is_error: bool,
        /// The harness's id of a sub-agent this tool started.
        subagent: Option<String>,
        ts: Option<String>,
    },
    /// Slash commands, interruptions, errors, compaction, model changes.
    Notice {
        text: String,
        error: bool,
    },
}

/// An image in a transcript: the entry that holds it and which of its images.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChatImage {
    pub entry: String,
    pub index: usize,
}

/// An image's bytes as the transcript keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageData {
    pub media_type: String,
    /// Base64.
    pub data: String,
}

/// A model a harness can run, for the model picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ModelInfo {
    /// Passed to the harness's `--model`.
    pub id: String,
    pub label: String,
    /// Grouping in the picker, e.g. "Always the latest" or a provider.
    pub group: String,
}
