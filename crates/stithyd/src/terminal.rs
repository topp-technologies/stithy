use std::sync::Arc;

use stithy_core::TerminalHost;

/// The terminal host a runner's agents run in: tmux, on a socket of its own
/// (`STITHY_RUNNER_TMUX_SOCKET`, else `stithy-runner`), apart from any other
/// tmux of the account. Doesn't touch the disk; the runner calls
/// [`TerminalHost::prepare`] before using it. `state` is the runner's
/// state folder.
pub fn host(state: &std::path::Path) -> Arc<dyn TerminalHost> {
    let socket = std::env::var("STITHY_RUNNER_TMUX_SOCKET").unwrap_or_else(|_| "stithy-runner".into());
    Arc::new(stithy_term_tmux::TmuxHost::new(&socket, &state.join("runtime")))
}
