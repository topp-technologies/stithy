//! A plugin's secret settings (a password field of its schema): kept sealed
//! where the settings are kept (`{"$sealed": "…"}`, see
//! `stithy_core::plugin::SEALED`), opened only for the plugin's call. A
//! sealed value is bound to its owner: a step's to its project and kind, a
//! channel's to its person. Copied anywhere else it can't be opened and has
//! to be filled in again.

use serde_json::{Map, Value};
use stithy_core::flow::KindInfo;
use stithy_core::plugin::{SEALED, secret_fields};
use stithy_core::{Node, ProjectId, Step};

use super::secrets::SecretBox;

/// The sealed value of a setting, if it is one.
fn sealed(value: &Value) -> Option<&str> {
    let o = value.as_object()?;
    if o.len() != 1 {
        return None;
    }
    o.get(SEALED)?.as_str()
}

/// Seals the texts of `settings`' secret fields `names`; an empty one is
/// removed (not set), a sealed one stays as it is.
pub fn seal(
    secrets: &SecretBox,
    owner: &str,
    names: &[String],
    settings: &mut Map<String, Value>,
) -> anyhow::Result<()> {
    for name in names {
        match settings.get(name) {
            Some(Value::String(text)) if text.is_empty() => {
                settings.remove(name);
            }
            Some(Value::String(text)) => {
                let value = secrets.seal(text, &format!("{owner}:{name}"))?;
                settings.insert(name.clone(), serde_json::json!({ SEALED: value }));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `settings` with each sealed value opened, for the plugin's call; one that
/// can't be (sealed for another owner) says which and where to fill it in.
pub fn open(secrets: &SecretBox, owner: &str, settings: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    settings
        .iter()
        .map(|(name, value)| match sealed(value) {
            Some(value) => secrets
                .open_sealed(value, &format!("{owner}:{name}"))
                .map(|text| (name.clone(), Value::String(text)))
                .map_err(|_| format!("its secret “{name}” was set somewhere else: fill it in again")),
            None => Ok((name.clone(), value.clone())),
        })
        .collect()
}

/// Whose a step's secrets are: its project's, for its kind.
pub fn step_owner(project: ProjectId, kind: &str) -> String {
    format!("step:{project}:{kind}")
}

/// Seals the secret settings of the plugin steps among `nodes`.
pub fn seal_nodes(
    secrets: &SecretBox,
    kinds: &[KindInfo],
    project: ProjectId,
    nodes: &mut [Node],
) -> anyhow::Result<()> {
    for node in nodes {
        let Step::Plugin(step) = &mut node.step else {
            continue;
        };
        let names = secret_fields(kinds.iter().find(|k| k.id == step.kind).and_then(|k| k.schema.as_ref()));
        if !names.is_empty() {
            seal(secrets, &step_owner(project, &step.kind), &names, &mut step.config)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_secret_setting_is_kept_sealed_and_opens_only_for_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let names = vec!["token".to_owned(), "spare".to_owned()];
        let mut settings = json!({ "room": "#ops", "token": "xoxb-1", "spare": "" })
            .as_object()
            .unwrap()
            .clone();
        seal(&secrets, "channel:alice:pager", &names, &mut settings).unwrap();
        assert_eq!(settings["room"], "#ops");
        assert!(!settings.contains_key("spare"), "an empty secret isn't set");
        let kept = settings["token"][SEALED].as_str().unwrap().to_owned();
        assert!(!kept.contains("xoxb"));

        // Saved again as the page has it: it stays.
        seal(&secrets, "channel:alice:pager", &names, &mut settings).unwrap();
        assert_eq!(settings["token"][SEALED], kept);
        assert_eq!(
            open(&secrets, "channel:alice:pager", &settings).unwrap()["token"],
            "xoxb-1"
        );

        let refused = open(&secrets, "channel:bob:pager", &settings).unwrap_err();
        assert!(refused.contains("“token” was set somewhere else"), "{refused}");
    }
}
