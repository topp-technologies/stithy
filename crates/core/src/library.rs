//! Library agents: ready-made agents, defined once (for all projects, or for
//! one) and picked when a session starts.
//!
//! Nothing here touches the harnesses' own config. A session's [`SessionKit`]
//! is resolved from the library when it starts (again on resume) and passed on
//! the command line: the agent's instructions as system prompt text, its
//! sub-agents as Claude Code's `--agents`. Instructions for every session,
//! skills and MCP servers live in the harnesses' own files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{HarnessId, LibraryItemId, ProjectId, UserId};

/// An agent in the library.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct LibraryItem {
    pub id: LibraryItemId,
    /// The project it belongs to; none for the global library.
    pub project_id: Option<ProjectId>,
    pub name: String,
    #[serde(flatten)]
    pub spec: AgentSpec,
    pub created_by: UserId,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A ready-made agent: who it is and what it may do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgentSpec {
    #[serde(default)]
    pub description: String,
    pub harness: HarnessId,
    /// A profile of the person starting it, by name, for launch options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The mode it starts in, one of its harness's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default)]
    pub access: Access,
    /// Whether it runs sandboxed: as the project says, or not at all.
    #[serde(default)]
    pub sandbox: AgentSandbox,
    /// Its instructions (Markdown), e.g. review guidelines.
    #[serde(default)]
    pub instructions: String,
    /// Other library agents it can hand work to (Stithy's `run_subagent`
    /// tool), whatever their harness and its own.
    #[serde(default)]
    pub subagents: Vec<String>,
    /// Plugin tools it doesn't get, of those the project's plugins offer:
    /// a tool's name (`deploy_desk_deploy_status`) or a plugin's id for all of its.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leave_out: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AgentSandbox {
    /// As the project's settings say (sandboxed by default).
    #[default]
    Inherit,
    /// Never sandboxed, e.g. an agent that deploys.
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Reads and runs read-only commands; Stithy blocks every change to files.
    ReadOnly,
    #[default]
    Edit,
}

/// Checks one agent on its own; its sub-agents are checked by [`check_references`].
/// `harness` is the agent's harness.
pub fn validate(name: &str, agent: &AgentSpec, harness: &crate::HarnessDescriptor) -> Result<(), String> {
    check_name(name)?;
    if let Some(mode) = &agent.mode
        && !harness.accepts_mode(mode)
    {
        return Err(format!("{} has no mode {mode}", harness.name));
    }
    if agent.subagents.iter().any(|s| s == name) {
        return Err("an agent can't be its own sub-agent".into());
    }
    Ok(())
}

/// Names: lowercase letters, digits, `-` and `_`, as agents are named in the harnesses.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err("names use lowercase letters, digits, - and _ (up to 64), e.g. code-reviewer".into())
    }
}

/// The library as a session in `project` sees it: the global agents, with
/// the project's replacing global ones of the same name.
pub fn effective(items: &[LibraryItem], project: Option<ProjectId>) -> Vec<LibraryItem> {
    let mut out: BTreeMap<&str, &LibraryItem> = BTreeMap::new();
    for item in items.iter().filter(|i| i.project_id.is_none()) {
        out.insert(&item.name, item);
    }
    for item in items
        .iter()
        .filter(|i| i.project_id.is_some() && i.project_id == project)
    {
        out.insert(&item.name, item);
    }
    out.into_values().cloned().collect()
}

/// The sub-agents an agent refers to that `items` lacks, as "agent foo".
pub fn check_references(agent: &AgentSpec, items: &[LibraryItem]) -> Vec<String> {
    agent
        .subagents
        .iter()
        .filter(|n| !items.iter().any(|i| &i.name == *n))
        .map(|n| format!("agent {n}"))
        .collect()
}

/// What a session gets from the library.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct SessionKit {
    /// The agent it runs as, if any.
    pub agent: Option<String>,
    /// System prompt text: the agent's instructions.
    pub instructions: Option<String>,
    pub subagents: Vec<SubagentDef>,
    pub read_only: bool,
    /// Sub-agents that no longer exist; left out.
    pub missing: Vec<String>,
}

/// A library agent a session can hand work to: it runs as a session of its
/// own, tracked under the one that started it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SubagentDef {
    pub name: String,
    pub description: String,
}

/// Resolves what a session gets from `items` (see [`effective`]), running as
/// `agent` if given. Fails only when that agent doesn't exist.
pub fn resolve(items: &[LibraryItem], agent: Option<&str>) -> Result<SessionKit, String> {
    let find = |name: &str| items.iter().find(|i| i.name == name).map(|i| &i.spec);
    let Some(name) = agent else {
        return Ok(SessionKit::default());
    };
    let spec = find(name).ok_or_else(|| format!("there is no agent named {name} in the library"))?;
    let text = |spec: &AgentSpec| Some(spec.instructions.trim().to_owned()).filter(|t| !t.is_empty());
    let subagents = spec
        .subagents
        .iter()
        .filter_map(|name| {
            let sub = find(name)?;
            Some(SubagentDef {
                name: name.clone(),
                description: if sub.description.trim().is_empty() {
                    format!("The {name} agent")
                } else {
                    sub.description.clone()
                },
            })
        })
        .collect();
    Ok(SessionKit {
        agent: Some(name.to_owned()),
        instructions: text(spec),
        subagents,
        read_only: spec.access == Access::ReadOnly,
        missing: check_references(spec, items),
    })
}

/// A starting point for a code review agent.
/// The agents the built-in blocks start by name, with what they are when a
/// project has none of that name yet: a workflow that uses one brings it along.
pub fn block_agents() -> Vec<(&'static str, AgentSpec)> {
    vec![("code-reviewer", example_code_reviewer())]
}

pub fn example_code_reviewer() -> AgentSpec {
    AgentSpec {
        description: "Reviews a task's changes against the team's guidelines and reports what to fix".into(),
        harness: HarnessId::DEFAULT,
        profile: None,
        model: None,
        mode: None,
        access: Access::ReadOnly,
        sandbox: AgentSandbox::Inherit,
        instructions: "You review code; you don't change it. Your access is read-only.\n\n\
                       Look at the task, its plan if there is one, and the changes on the branch \
                       (`git diff` against the base branch, `git log`). Check:\n\n\
                       - Correctness: does it do what the task asks, including edge cases and errors?\n\
                       - Tests: are the changes covered, and do the tests check behaviour rather than details?\n\
                       - Security: input handling, secrets, permissions.\n\
                       - Scope: nothing unrelated changed, no leftover debugging or dead code.\n\
                       - Readability: names, structure, and comments where the code isn't obvious.\n\n\
                       Report each finding with file:line, what is wrong and what to do instead. \
                       Separate what must change from suggestions. End with a verdict: approve, or changes needed."
            .into(),
        subagents: Vec::new(),
        leave_out: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(project: Option<ProjectId>, name: &str, spec: AgentSpec) -> LibraryItem {
        LibraryItem {
            id: LibraryItemId::new(),
            project_id: project,
            name: name.into(),
            spec,
            created_by: UserId::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn agent(instructions: &str) -> AgentSpec {
        AgentSpec {
            instructions: instructions.into(),
            ..example_code_reviewer()
        }
    }

    #[test]
    fn project_agents_override_global_ones() {
        let p = ProjectId::new();
        let other = ProjectId::new();
        let items = vec![
            item(None, "style", agent("global style")),
            item(Some(p), "style", agent("project style")),
            item(Some(other), "secret", agent("other project")),
            item(None, "base", agent("global base")),
        ];
        let seen = effective(&items, Some(p));
        let texts: Vec<_> = seen.iter().map(|i| i.spec.instructions.as_str()).collect();
        assert_eq!(texts, ["global base", "project style"]);
        assert_eq!(effective(&items, None).len(), 2);
    }

    #[test]
    fn agents_get_their_instructions_sub_agents_and_access() {
        let reviewer = example_code_reviewer();
        let mut builder = agent("Build it.");
        builder.access = Access::Edit;
        builder.subagents = vec!["code-reviewer".into(), "gone".into()];
        let items = vec![item(None, "code-reviewer", reviewer), item(None, "builder", builder)];

        assert_eq!(resolve(&items, None).unwrap(), SessionKit::default());

        let kit = resolve(&items, Some("code-reviewer")).unwrap();
        assert!(kit.instructions.unwrap().starts_with("You review code"));
        assert!(kit.read_only && kit.missing.is_empty());

        let kit = resolve(&items, Some("builder")).unwrap();
        assert!(!kit.read_only);
        assert_eq!(kit.instructions.as_deref(), Some("Build it."));
        assert_eq!(kit.subagents.len(), 1);
        assert_eq!(kit.subagents[0].name, "code-reviewer");
        assert_eq!(kit.missing, ["agent gone"]);

        assert!(resolve(&items, Some("nobody")).is_err());
    }

    #[test]
    fn stored_agents_from_before_the_other_kinds_went_still_read() {
        let old = r#"{"kind":"agent","harness":"claude","instructions":"x","skills":["a"],"mcp_servers":[],"uses_instructions":["b"]}"#;
        let spec: AgentSpec = serde_json::from_str(old).unwrap();
        assert_eq!(spec.instructions, "x");
    }

    #[test]
    fn validation() {
        assert!(check_name("code-reviewer").is_ok());
        for bad in ["", "Code", "-x", "a b", &"x".repeat(65)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        let claude = crate::harness::test_harness(HarnessId::CLAUDE, &["plan", "acceptEdits"]);
        let pi = crate::harness::test_harness(HarnessId::PI, &["plan", "default"]);
        let mut agent = example_code_reviewer();
        agent.mode = Some("plan".into());
        assert!(validate("r", &agent, &claude).is_ok());
        agent.subagents = vec!["r".into()];
        assert!(validate("r", &agent, &claude).is_err());
        agent.subagents.clear();
        agent.harness = HarnessId::PI;
        agent.mode = Some("acceptEdits".into());
        assert!(validate("r", &agent, &pi).is_err());
        agent.mode = None;
        // Any harness's agents hand work to sub-agents.
        agent.subagents = vec!["other".into()];
        assert!(validate("r", &agent, &pi).is_ok());
    }
}
