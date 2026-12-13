use crate::WIT_VERSION;

/// Why a plugin couldn't be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("the plugin host couldn't start: {0}")]
    Engine(String),
    #[error("not a valid plugin: {0}")]
    Compile(String),
    /// The component imports something that wasn't granted (or doesn't exist).
    #[error("the plugin asks for something it wasn't allowed: {0}")]
    NotGranted(String),
    /// It was built against another version of the plugin interface's WIT.
    #[error(
        "the plugin was built for version {0} of Stithy's plugin interface; this Stithy offers {WIT_VERSION}: install a version of it made for this one"
    )]
    OtherInterface(String),
    /// It couldn't say what it is (a harness's description).
    #[error("the plugin couldn't say what it is: {0}")]
    Describe(String),
}

impl LoadError {
    pub(crate) fn engine(e: impl std::fmt::Display) -> Self {
        Self::Engine(format!("{e:#}"))
    }
    pub(crate) fn compile(e: impl std::fmt::Display) -> Self {
        Self::Compile(format!("{e:#}"))
    }
    pub(crate) fn not_granted(e: impl std::fmt::Display) -> Self {
        Self::NotGranted(format!("{e:#}"))
    }
}

/// Why a call into a plugin failed. Every one of them counts against the plugin's
/// health; none of them affects the daemon.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginError {
    /// The plugin crashed: a panic, a bad memory access, `unreachable`.
    #[error("the plugin crashed: {0}")]
    Trap(String),
    #[error("the plugin ran out of time")]
    Timeout,
    #[error("the plugin ran out of memory")]
    OutOfMemory,
    /// A host function panicked while the plugin called it (a bug in Stithy).
    #[error("Stithy failed while the plugin called it: {0}")]
    HostPanic(String),
    /// What the plugin answered isn't what the call asks for (JSON of the wrong shape).
    #[error("the plugin answered something Stithy can't read: {0}")]
    Answer(String),
}

impl PluginError {
    /// What happened in a line, without the WebAssembly backtrace a crash
    /// comes with: for a person; the whole error goes to the plugin's log.
    pub fn brief(&self) -> String {
        match self {
            Self::Trap(why) => {
                let cause = why.rfind("wasm trap: ").map_or(why.as_str(), |at| &why[at..]);
                let line = cause.lines().next().unwrap_or(cause);
                format!("the plugin crashed ({})", line.trim())
            }
            other => other.to_string(),
        }
    }
}

#[cfg(test)]
mod brief_tests {
    use super::PluginError;

    #[test]
    fn a_crash_is_told_without_its_backtrace() {
        let trap = PluginError::Trap(
            "error while executing at wasm backtrace:\n    0: 0xac68 - <unknown>!<wasm function 175>: wasm trap: wasm `unreachable` instruction executed".into(),
        );
        assert_eq!(
            trap.brief(),
            "the plugin crashed (wasm trap: wasm `unreachable` instruction executed)"
        );
        assert_eq!(PluginError::Timeout.brief(), "the plugin ran out of time");
    }
}
