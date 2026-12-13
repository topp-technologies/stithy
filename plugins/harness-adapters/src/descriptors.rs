//! What Stithy knows about each built-in harness without running it.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use stithy_core::{
    Capability, FlagSpec, HarnessCatalog, HarnessDescriptor, HarnessId, ModeSpec, ModeSwitch, Transport,
};

pub static CLAUDE: LazyLock<HarnessDescriptor> = LazyLock::new(claude);
pub static PI: LazyLock<HarnessDescriptor> = LazyLock::new(pi);
pub static OMP: LazyLock<HarnessDescriptor> = LazyLock::new(omp);
pub static DEMO: LazyLock<HarnessDescriptor> = LazyLock::new(demo);
pub static COPILOT: LazyLock<HarnessDescriptor> = LazyLock::new(copilot);
pub static DEMO_ACP: LazyLock<HarnessDescriptor> = LazyLock::new(demo_acp);

fn flag(flag: &str, value: bool, help: &str) -> FlagSpec {
    FlagSpec {
        flag: flag.to_owned(),
        value,
        help: help.to_owned(),
    }
}

fn mode(id: &str, label: &str, description: &str, switchable: bool) -> ModeSpec {
    ModeSpec {
        id: id.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
        switchable,
        default: false,
    }
}

/// The mode the harness is in when none is chosen.
fn default_mode(id: &str, label: &str, description: &str) -> ModeSpec {
    ModeSpec {
        default: true,
        ..mode(id, label, description, true)
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|&v| v.to_owned()).collect()
}

fn aliases(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(from, to)| (from.to_owned(), to.to_owned()))
        .collect()
}

/// Claude Code's permission modes (`--permission-mode`); Shift+Tab cycles
/// through the first four.
fn claude_modes() -> Vec<ModeSpec> {
    vec![
        mode("manual", "Manual", "Asks before making changes", true),
        mode("acceptEdits", "Accept edits", "Edits files without asking", true),
        mode("plan", "Plan", "Makes a plan before changing anything", true),
        mode("auto", "Auto", "Decides about permissions itself", true),
        mode(
            "dontAsk",
            "Don't ask",
            "Refuses what isn't allowed beforehand, without asking",
            false,
        ),
        mode(
            "bypassPermissions",
            "Bypass permissions",
            "Never asks: everything is allowed",
            false,
        ),
    ]
}

pub fn claude() -> HarnessDescriptor {
    HarnessDescriptor {
        id: HarnessId::CLAUDE,
        name: "Claude Code".into(),
        short_name: "Claude".into(),
        program: "claude".into(),
        modes: claude_modes(),
        mode_switch: ModeSwitch::ShiftTab,
        mode_aliases: BTreeMap::new(),
        plan_mode: None,
        thinking_label: "Effort".into(),
        thinking_levels: strings(&["low", "medium", "high", "xhigh", "max"]),
        flags: vec![
            flag(
                "--allowedTools",
                true,
                "Tools allowed without asking, e.g. \"Bash(git:*) Edit\"",
            ),
            flag("--disallowedTools", true, "Tools the agent may not use"),
            flag(
                "--fallback-model",
                true,
                "Model to fall back to when the main one is overloaded",
            ),
            flag("--agent", true, "Run as one of the configured agents"),
            flag("--disable-slash-commands", false, "Disable all skills"),
        ],
        settings: true,
        asks_natively: true,
        permission_prompts: true,
        pastes_images: true,
        tutorial_only: false,
        transport: Default::default(),
        chat: true,
        chat_modes: Vec::new(),
        caveat: None,
        capabilities: vec![
            Capability::Screen,
            Capability::Transcripts,
            Capability::Subagents,
            Capability::Hooks,
        ],
        order: Some(10),
    }
}

/// pi's modes, kept by Stithy's pi extension: `default` is pi as it is
/// (every tool, no approvals), `plan` only reads.
pub fn pi() -> HarnessDescriptor {
    HarnessDescriptor {
        id: HarnessId::PI,
        name: "pi".into(),
        short_name: "pi".into(),
        program: "pi".into(),
        modes: vec![
            default_mode("default", "Default", "Changes files and runs commands without asking"),
            mode("plan", "Plan", "Only reads, then makes a plan", true),
        ],
        mode_switch: ModeSwitch::Extension,
        // pi plans in `plan` and works in `default`.
        mode_aliases: aliases(&[
            ("manual", "default"),
            ("acceptEdits", "default"),
            ("auto", "default"),
            ("dontAsk", "default"),
            ("bypassPermissions", "default"),
        ]),
        plan_mode: None,
        thinking_label: "Thinking".into(),
        thinking_levels: strings(&["off", "minimal", "low", "medium", "high", "xhigh", "max"]),
        flags: vec![
            flag("--tools", true, "Tools to enable, e.g. read,grep,find,ls"),
            flag("--exclude-tools", true, "Tools to disable"),
            flag("--models", true, "Models to cycle through with Ctrl+P"),
            flag("--no-context-files", false, "Don't load AGENTS.md and CLAUDE.md"),
            flag("--no-skills", false, "Don't load skills"),
            flag("--no-prompt-templates", false, "Don't load prompt templates"),
        ],
        settings: false,
        asks_natively: false,
        permission_prompts: false,
        pastes_images: false,
        tutorial_only: false,
        transport: Default::default(),
        chat: true,
        chat_modes: Vec::new(),
        caveat: None,
        capabilities: vec![Capability::Transcripts],
        order: Some(20),
    }
}

/// Oh My Pi's approval modes (`always-ask` asks before writing and running
/// commands, `write` only before commands, `yolo` never), `plan`, which only
/// reads, and `omp-plan`, omp's own plan mode: it writes a plan and ends the
/// turn with omp's plan review, which Stithy answers (leaving the mode
/// carries the plan out, a prompt refines it). Stithy's omp extension keeps
/// them.
pub fn omp() -> HarnessDescriptor {
    HarnessDescriptor {
        id: HarnessId::OMP,
        name: "Oh My Pi".into(),
        short_name: "omp".into(),
        program: "omp".into(),
        modes: vec![
            mode(
                "always-ask",
                "Ask",
                "Asks before editing files and running commands",
                true,
            ),
            mode(
                "write",
                "Edits",
                "Edits files without asking, asks before commands",
                true,
            ),
            mode("plan", "Plan", "Only reads, then makes a plan", true),
            mode(
                "omp-plan",
                "Plan + review",
                "omp's own plan mode: writes a plan, then waits for your review (Approve carries it out)",
                true,
            ),
            mode("yolo", "Yolo", "Edits files and runs commands without asking", true),
        ],
        mode_switch: ModeSwitch::Extension,
        // pi's `default` asks for nothing, as `yolo` doesn't.
        mode_aliases: aliases(&[
            ("manual", "always-ask"),
            ("acceptEdits", "write"),
            ("default", "yolo"),
            ("auto", "yolo"),
            ("dontAsk", "yolo"),
            ("bypassPermissions", "yolo"),
        ]),
        plan_mode: Some("omp-plan".into()),
        thinking_label: "Thinking".into(),
        thinking_levels: strings(&["off", "minimal", "low", "medium", "high", "xhigh", "max", "auto"]),
        flags: vec![
            flag("--tools", true, "Tools to enable, e.g. read,grep,find,ls"),
            flag("--models", true, "Models to cycle through with Ctrl+P"),
            flag("--smol", true, "Fast model for lightweight work"),
            flag("--slow", true, "Reasoning model for thorough analysis"),
            flag("--max-cost", true, "Stop the session at this spend in USD"),
            flag("--advisor", false, "Have the advisor review each turn"),
            flag("--no-lsp", false, "No LSP tools, formatting or diagnostics"),
            flag("--no-context-files", false, "Don't load AGENTS.md and CLAUDE.md"),
            flag("--no-skills", false, "Don't load skills"),
            flag("--no-rules", false, "Don't load rules"),
        ],
        settings: false,
        asks_natively: false,
        permission_prompts: true,
        pastes_images: false,
        tutorial_only: false,
        transport: Default::default(),
        chat: true,
        chat_modes: Vec::new(),
        caveat: None,
        capabilities: vec![Capability::Transcripts, Capability::Waits],
        order: Some(30),
    }
}

/// GitHub Copilot CLI over the Agent Client Protocol (`copilot --acp`):
/// its modes and models are what it says when a session starts.
pub fn copilot() -> HarnessDescriptor {
    HarnessDescriptor {
        id: crate::copilot_id(),
        name: "GitHub Copilot CLI".into(),
        short_name: "Copilot".into(),
        program: "copilot".into(),
        modes: Vec::new(),
        mode_switch: ModeSwitch::Extension,
        mode_aliases: Default::default(),
        plan_mode: None,
        thinking_label: "Thinking".into(),
        thinking_levels: Vec::new(),
        flags: Vec::new(),
        settings: false,
        asks_natively: false,
        permission_prompts: true,
        pastes_images: false,
        tutorial_only: false,
        transport: Transport::Acp,
        chat: false,
        chat_modes: Vec::new(),
        // github/copilot-cli#845: in ACP mode it runs its tools without asking.
        caveat: Some("Copilot runs its tools without asking Stithy: keep its sessions in the sandbox.".into()),
        capabilities: Vec::new(),
        order: None,
    }
}

/// Stithy's scripted agent that speaks the Agent Client Protocol: a
/// session without a terminal, for the tests and for trying one out.
pub fn demo_acp() -> HarnessDescriptor {
    HarnessDescriptor {
        id: crate::demo_acp_id(),
        name: "Demo agent (no terminal)".into(),
        short_name: "Demo ACP".into(),
        program: "stithyd".into(),
        // Stithy's four (`fit_acp`); the agent's own are ask, edit and plan.
        modes: Vec::new(),
        mode_switch: ModeSwitch::Extension,
        mode_aliases: BTreeMap::new(),
        plan_mode: None,
        thinking_label: "Thinking".into(),
        thinking_levels: Vec::new(),
        flags: Vec::new(),
        settings: false,
        asks_natively: false,
        permission_prompts: false,
        pastes_images: false,
        // Beside the other demo agent, in the tutorial's example project only.
        tutorial_only: true,
        transport: Transport::Acp,
        chat: false,
        chat_modes: Vec::new(),
        caveat: None,
        capabilities: Vec::new(),
        order: None,
    }
}

/// The tutorial's scripted agent; it takes Claude Code's command line and
/// answers like it.
pub fn demo() -> HarnessDescriptor {
    HarnessDescriptor {
        id: HarnessId::DEMO,
        name: "Demo agent".into(),
        short_name: "Demo".into(),
        program: "stithyd".into(),
        modes: claude_modes(),
        mode_switch: ModeSwitch::ShiftTab,
        mode_aliases: BTreeMap::new(),
        plan_mode: None,
        thinking_label: "Thinking".into(),
        thinking_levels: Vec::new(),
        flags: Vec::new(),
        settings: false,
        asks_natively: true,
        permission_prompts: true,
        pastes_images: false,
        tutorial_only: true,
        transport: Default::default(),
        chat: true,
        chat_modes: Vec::new(),
        caveat: None,
        capabilities: vec![Capability::Screen, Capability::Transcripts, Capability::Hooks],
        order: Some(40),
    }
}

/// The built-in harnesses.
pub fn catalog() -> HarnessCatalog {
    HarnessCatalog::new(vec![claude(), pi(), omp(), demo()])
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use stithy_core::ProfileSpec;

    use super::*;

    fn spec(harness: HarnessId) -> ProfileSpec {
        ProfileSpec {
            terminal: false,
            name: " Plan ".into(),
            harness,
            model: Some(" ".into()),
            permission_mode: None,
            thinking: None,
            settings: Value::Null,
            args: Vec::new(),
        }
    }

    #[test]
    fn normalizes_blank_fields() {
        let p = spec(HarnessId::CLAUDE).normalize(&claude()).unwrap();
        assert_eq!((p.name.as_str(), p.model), ("Plan", None));
        assert_eq!(p.settings, json!({}));
    }

    #[test]
    fn checks_harness_specific_options() {
        let mut p = spec(HarnessId::CLAUDE);
        p.permission_mode = Some("plan".into());
        p.thinking = Some("high".into());
        p.settings = json!({"env": {"A": "1"}});
        assert!(p.clone().normalize(&claude()).is_ok());
        p.permission_mode = Some("yolo".into());
        assert!(p.normalize(&claude()).is_err());

        let mut p = spec(HarnessId::PI);
        p.permission_mode = Some("plan".into());
        assert!(p.clone().normalize(&pi()).is_ok());
        // A chat has Stithy's modes; a terminal only pi's own.
        p.permission_mode = Some("acceptEdits".into());
        assert!(p.clone().normalize(&pi()).is_ok());
        p.terminal = true;
        assert!(p.normalize(&pi()).is_err());
        let mut p = spec(HarnessId::PI);
        p.settings = json!({"x": 1});
        assert!(p.normalize(&pi()).is_err());
        let mut p = spec(HarnessId::PI);
        p.thinking = Some("minimal".into());
        assert!(p.normalize(&pi()).is_ok());
        let mut p = spec(HarnessId::CLAUDE);
        p.settings = json!([1]);
        assert!(p.normalize(&claude()).is_err());
    }

    #[test]
    fn modes_across_harnesses() {
        let (claude, pi, omp) = (claude(), pi(), omp());
        assert_eq!(claude.mode_for("plan"), Some("plan"));
        assert_eq!(claude.mode_for("default"), None);
        assert_eq!(pi.mode_for("plan"), Some("plan"));
        assert_eq!(pi.mode_for("auto"), Some("default"));
        assert_eq!(pi.mode_for("yolo"), None);
        assert_eq!(omp.mode_for("plan"), Some("plan"));
        assert_eq!(omp.mode_for("manual"), Some("always-ask"));
        assert_eq!(omp.mode_for("acceptEdits"), Some("write"));
        assert_eq!(omp.mode_for("default"), Some("yolo"));
        assert_eq!(omp.mode_for("write"), Some("write"));
        assert_eq!(claude.switch_modes(), ["manual", "acceptEdits", "plan", "auto"]);
    }

    #[test]
    fn workflows_fit_their_harness() {
        use stithy_core::{Step, Workflow};
        let mut wf = Workflow::plan_build_review().with_harness(HarnessId::OMP);
        wf.fit_harnesses(&catalog());
        let modes: Vec<_> = wf
            .nodes
            .iter()
            .filter_map(|n| match &n.step {
                Step::StartSession { mode, role, .. } => Some((role.clone(), mode.clone())),
                _ => None,
            })
            .collect();
        // omp plans in its own plan mode.
        assert!(
            modes.contains(&(Some("builder".into()), Some("omp-plan".into()))),
            "{modes:?}"
        );
        wf.validate().unwrap();
        wf.check_harnesses(&catalog()).unwrap();
        // Others keep their modes, fitted.
        let mut pi = Workflow::plan_build_review().with_harness(HarnessId::PI);
        pi.fit_harnesses(&catalog());
        assert!(!format!("{:?}", pi.nodes).contains("omp-plan"));
        pi.check_harnesses(&catalog()).unwrap();
    }

    #[test]
    fn only_allowlisted_args() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let (claude, pi) = (claude(), pi());
        assert!(
            claude
                .check_args(&args(&["--allowedTools", "Bash(git:*) Edit"]))
                .is_ok()
        );
        assert!(claude.check_args(&args(&["--disable-slash-commands"])).is_ok());
        assert!(claude.check_args(&args(&["--dangerously-skip-permissions"])).is_err());
        assert!(claude.check_args(&args(&["--allowedTools"])).is_err());
        // A value can't smuggle in another flag.
        assert!(claude.check_args(&args(&["--agent", "--mcp-config"])).is_err());
        assert!(claude.check_args(&args(&["--agent", "a\nb"])).is_err());
        assert!(pi.check_args(&args(&["--tools", "read,grep", "--no-skills"])).is_ok());
        assert!(pi.check_args(&args(&["-e", "/tmp/x.ts"])).is_err());
        assert!(pi.check_args(&args(&["--allowedTools", "x"])).is_err());
    }
}
