//! ACP agents an admin adds: any coding agent that speaks the Agent
//! Client Protocol, by its command line, without a plugin. Each is a harness
//! of its own, `acp-<slug>`, whose descriptor Stithy builds from the entry;
//! its modes and models come from what the agent says ([`crate::LearnedHarness`]).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{HarnessDescriptor, HarnessId, ModeSwitch, Transport};

/// What an admin entered in Settings → Agents. Its variables (keys and the
/// like) are set on each runner, in its `runner.toml`, never on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AcpAgent {
    /// Made from the name when it is added; its harness is `acp-<slug>`.
    pub slug: String,
    pub name: String,
    /// The program, by name on the account's PATH or by its path.
    pub command: String,
    pub args: Vec<String>,
    /// Where it keeps its own files (`~/.gemini`, `$XDG_CONFIG_HOME/x`): it may
    /// write there in the sandbox.
    pub files: Vec<String>,
}

/// An ACP agent as an admin adds or changes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AcpAgentInput {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

/// Its harness's id is this followed by the slug.
pub const PREFIX: &str = "acp-";

impl AcpAgent {
    pub fn harness(&self) -> HarnessId {
        HarnessId::new(&format!("{PREFIX}{}", self.slug)).expect("checked when it was added")
    }

    /// What its harness is: a conversation over ACP, whose modes the agent names.
    pub fn descriptor(&self) -> HarnessDescriptor {
        HarnessDescriptor {
            id: self.harness(),
            name: self.name.clone(),
            short_name: self.name.clone(),
            program: self.command.clone(),
            modes: Vec::new(),
            mode_switch: ModeSwitch::Extension,
            mode_aliases: Default::default(),
            plan_mode: None,
            thinking_label: String::new(),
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
            caveat: None,
            capabilities: Vec::new(),
            order: None,
        }
    }
}

/// The slug a name makes: lowercase letters and digits, words joined by `-`.
pub fn slug(name: &str) -> Result<String, String> {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_owned();
    if !slug.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Err("the name has to start with a letter".into());
    }
    if slug.len() + PREFIX.len() > 40 {
        return Err("the name is too long".into());
    }
    Ok(slug)
}

impl AcpAgentInput {
    /// Trimmed, and checked: a name, a command, variables' names as a shell writes them.
    pub fn normalize(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_owned();
        self.command = self.command.trim().to_owned();
        if self.name.is_empty() {
            return Err("an agent needs a name".into());
        }
        if self.command.is_empty() {
            return Err("an agent needs the command that starts it".into());
        }
        if self.command.contains(char::is_whitespace) {
            return Err("the command is one program: put what follows it under arguments".into());
        }
        self.args.retain(|a| !a.is_empty());
        self.files = self
            .files
            .into_iter()
            .map(|f| f.trim().to_owned())
            .filter(|f| !f.is_empty())
            .collect();
        if let Some(f) = self
            .files
            .iter()
            .find(|f| !(f.starts_with("~/") || f.starts_with('$') || f.starts_with('/')))
        {
            return Err(format!("{f} isn't ~/…, $VARIABLE/… or /…"));
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_makes_its_harness() {
        assert_eq!(slug(" Gemini CLI! ").unwrap(), "gemini-cli");
        assert!(slug("2 agents").is_err());
        assert!(slug("…").is_err());
        let agent = AcpAgent {
            slug: "gemini-cli".into(),
            name: "Gemini CLI".into(),
            command: "gemini".into(),
            args: vec!["--experimental-acp".into()],
            files: Vec::new(),
        };
        let d = agent.descriptor();
        assert_eq!(d.id.as_str(), "acp-gemini-cli");
        assert_eq!((d.transport, d.program.as_str()), (Transport::Acp, "gemini"));
    }

    #[test]
    fn checks_what_an_admin_entered() {
        let ok = AcpAgentInput {
            name: " Gemini ".into(),
            command: "gemini".into(),
            args: vec!["--experimental-acp".into(), String::new()],
            files: vec!["~/.gemini".into(), " ".into()],
        }
        .normalize()
        .unwrap();
        assert_eq!((ok.name.as_str(), ok.args.len(), ok.files.len()), ("Gemini", 1, 1));
        let bad = |f: fn(&mut AcpAgentInput)| {
            let mut i = ok.clone();
            f(&mut i);
            i.normalize().is_err()
        };
        assert!(bad(|i| i.command = "gemini --acp".into()));
        assert!(bad(|i| i.files = vec!["gemini".into()]));
        assert!(bad(|i| i.name = " ".into()));
    }
}
