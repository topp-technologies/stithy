//! Reading a session's conversation: the harness's adapter finds and parses
//! it, the session's runner reads the files as the agent's account.

use std::path::Path;

use stithy_core::fence::FencedIo;
use stithy_core::{AccountIo, HarnessAdapter, Transcript, TranscriptQuery};

/// Transcripts larger than this are not rendered.
const MAX_TRANSCRIPT_BYTES: u64 = 64 * 1024 * 1024;

/// What the query asks of the session's conversation.
pub(super) async fn read(adapter: &dyn HarnessAdapter, io: &dyn AccountIo, query: &TranscriptQuery) -> Transcript {
    // Only files in the places the harness was allowed: its answers name them.
    let fenced = adapter.fence().map(|fence| FencedIo::new(io, fence));
    let io: &dyn AccountIo = match &fenced {
        Some(fenced) => fenced,
        None => io,
    };
    let main = match &query.reported {
        Some(path) => Some(path.clone()),
        None => match query.conversation.as_deref() {
            Some(conversation) => adapter.default_transcript(io, &query.cwd, conversation).await,
            None => None,
        },
    };
    let Some(main) = main else { return Transcript::default() };
    let path = match &query.agent_id {
        Some(agent) => match adapter.subagent_transcript(&main, agent).await {
            Some(path) => path,
            None => return Transcript::default(),
        },
        None => main.clone(),
    };
    if query.usage_only && query.agent_id.is_none() {
        return usage(adapter, io, &path, query.model_only).await;
    }
    let Some(content) = text(io, &path, MAX_TRANSCRIPT_BYTES).await else {
        return Transcript::default();
    };
    if let Some(image) = &query.image {
        return Transcript {
            available: true,
            image: adapter.transcript_image(&content, image).await,
            ..Transcript::default()
        };
    }
    let subagent = query.agent_id.is_some();
    let model = if subagent {
        None
    } else {
        adapter.transcript_model(&content).await
    };
    if query.model_only {
        return Transcript {
            available: true,
            model,
            ..Transcript::default()
        };
    }
    let mut items = adapter.parse_transcript(&content).await;
    if !subagent {
        adapter.link_subagents(io, &main, &mut items).await;
    }
    Transcript {
        available: true,
        items,
        model,
        ..Transcript::default()
    }
}

/// The tokens of a conversation and its sub-agents (and its model, when
/// `with_model`). Usage needs the whole file, so only the account's limit applies.
async fn usage(adapter: &dyn HarnessAdapter, io: &dyn AccountIo, main: &Path, with_model: bool) -> Transcript {
    let Some(content) = text(io, main, stithy_core::MAX_READ_BYTES).await else {
        return Transcript::default();
    };
    let mut usage = adapter.transcript_usage(&content).await;
    let model = if with_model {
        adapter.transcript_model(&content).await
    } else {
        None
    };
    drop(content);
    for sub in adapter.subagent_transcripts(io, main).await {
        if let Some(content) = text(io, &sub, stithy_core::MAX_READ_BYTES).await {
            for m in adapter.transcript_usage(&content).await {
                stithy_core::usage::add_to(&mut usage, &m.model, &m.usage);
            }
        }
    }
    Transcript {
        available: true,
        model,
        usage,
        ..Transcript::default()
    }
}

/// A file of the account; a refused one is logged, and read as missing.
async fn text(io: &dyn AccountIo, path: &Path, max: u64) -> Option<String> {
    match io.read_file(path, max).await {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(path = %path.display(), "not reading the transcript: {e}");
            None
        }
    }
}
