//! The board assistant's plugin work: it hands what the person
//! wants built to a development session of a plugin in one of their
//! collections, and follows up on it there.

use serde_json::{Value, json};
use stithy_core::{AgentSession, PluginCollection, SessionState, User};

use super::super::{AgentTools, ToolSpec, pretty, str_arg};
use crate::services::{ServiceError, ServiceResult};

/// The tools' names, for the board's dispatch.
pub(super) const NAMES: [&str; 4] = [
    "plugin_collections",
    "develop_plugin",
    "plugin_session_status",
    "send_to_plugin_session",
];

pub(super) fn specs() -> Vec<ToolSpec> {
    let obj = |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
    let session = json!({ "type": "string", "description": "The session's id, as develop_plugin gave it" });
    vec![
        ToolSpec {
            name: "plugin_collections",
            description: "The plugin collections the person may develop plugins in (Marketplace → Development), \
                          with their plugins: released version, whether the person develops it, their sessions. \
                          Look here before develop_plugin, and in marketplace_search before building anything.",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "develop_plugin",
            description: "Have an agent build or change a plugin for what the person wants that Stithy doesn't \
                          do (a view of their own, a tool for agents, a step for workflows): it works in a \
                          development session of the plugin, in one of the person's collections, and the person \
                          sees its working copy at once wherever its views show. `plugin`: an existing plugin's \
                          id; `new_name`: a new plugin's name instead. `request`: what it should do and show, in \
                          the person's terms. A session of theirs on that plugin that is still open gets the \
                          request; otherwise a new one starts. Releasing it is the person's, on the plugin's page.",
            input_schema: obj(
                json!({
                    "collection": { "type": "string", "description": "A collection's id or name, from plugin_collections" },
                    "plugin": { "type": "string" },
                    "new_name": { "type": "string", "description": "A short name for a new plugin, e.g. Task graph" },
                    "request": { "type": "string", "description": "What to build or change, in Markdown" },
                    "harness": { "type": "string", "description": "The id of a harness that runs here; defaults to the server's preferred one" },
                    "model": { "type": "string" }
                }),
                &["collection", "request"],
            ),
        },
        ToolSpec {
            name: "plugin_session_status",
            description: "How a plugin's development session is doing: its state and its last message.",
            input_schema: obj(json!({ "session": session }), &["session"]),
        },
        ToolSpec {
            name: "send_to_plugin_session",
            description: "Send more to a plugin's development session: what the person said about it.",
            input_schema: obj(
                json!({ "session": session, "text": { "type": "string" } }),
                &["session", "text"],
            ),
        },
    ]
}

/// Where the person follows a session: a Markdown link, which the chat shows as one.
fn link(c: &PluginCollection, plugin: &str, session: &AgentSession) -> String {
    format!(
        "[Follow the session](/marketplace/develop/{}/{plugin}/sessions/{})",
        c.id, session.id
    )
}

impl AgentTools {
    pub(super) async fn plugin_dev(&self, caller: &AgentSession, name: &str, args: &Value) -> ServiceResult<String> {
        let (Some(collections), Some(plugins)) = (&self.collections, &self.plugins) else {
            return Err(ServiceError::Invalid("this Stithy has no plugin collections".into()));
        };
        let user_id = caller
            .user_id
            .ok_or_else(|| ServiceError::Invalid("this conversation is nobody's".into()))?;
        let user: User = collections.person(user_id).await?;
        match name {
            "plugin_collections" => {
                let mut out = Vec::new();
                for view in collections.list(&user).await? {
                    let c = &view.collection;
                    let mut list = Vec::new();
                    for p in &view.plugins {
                        let sessions: Vec<Value> = collections
                            .sessions_of(&user, c, &p.id)
                            .await?
                            .iter()
                            .filter(|s| s.state != SessionState::Exited)
                            .map(|s| json!({ "session": s.id, "title": s.title, "state": s.state }))
                            .collect();
                        list.push(json!({
                            "id": p.id,
                            "name": p.name,
                            "description": p.description,
                            "released": p.released_version,
                            "developing": p.developing,
                            "open_sessions": sessions,
                        }));
                    }
                    out.push(json!({
                        "id": c.id,
                        "name": c.name,
                        "for": view.scope_name,
                        "can_develop": c.writable,
                        "plugins": list,
                    }));
                }
                Ok(if out.is_empty() {
                    "The person has no plugin collection. One is made in Marketplace → Development → New \
                     collection: ask them to make one (only for them, or for their team), then develop there."
                        .into()
                } else {
                    pretty(&json!(out))
                })
            }
            "develop_plugin" => {
                let wanted = str_arg(args, "collection")?.trim();
                let view = collections
                    .list(&user)
                    .await?
                    .into_iter()
                    .find(|v| v.collection.id.to_string() == wanted || v.collection.name.eq_ignore_ascii_case(wanted))
                    .ok_or_else(|| {
                        ServiceError::Invalid(format!(
                            "the person has no collection “{wanted}”: plugin_collections lists theirs"
                        ))
                    })?;
                let c = view.collection.clone();
                let request = str_arg(args, "request")?.trim();
                if request.is_empty() {
                    return Err(ServiceError::Invalid("`request` says what to build".into()));
                }
                let plugin = match (
                    args.get("plugin")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|p| !p.is_empty()),
                    args.get("new_name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|n| !n.is_empty()),
                ) {
                    (Some(id), _) => {
                        if !view.plugins.iter().any(|p| p.id == id) {
                            return Err(ServiceError::Invalid(format!(
                                "{} has no plugin “{id}”: give `new_name` to make one",
                                c.name
                            )));
                        }
                        id.to_owned()
                    }
                    (None, Some(new)) => collections.new_plugin(&user, &c, new, None).await?.0,
                    (None, None) => {
                        return Err(ServiceError::Invalid(
                            "`plugin` (an existing one's id) or `new_name` (a new one's)".into(),
                        ));
                    }
                };
                let open = collections
                    .sessions_of(&user, &c, &plugin)
                    .await?
                    .into_iter()
                    .find(|s| s.state != SessionState::Exited);
                if let Some(session) = open {
                    self.sessions.send_prompt(&session, request, true).await?;
                    return Ok(format!(
                        "Sent to the open development session of {plugin} (session {}). Give the person this link \
                         to follow it, as it is: {}. plugin_session_status says how it is doing.",
                        session.id,
                        link(&c, &plugin, &session)
                    ));
                }
                let harness = match args.get("harness").and_then(Value::as_str) {
                    Some(h) => h
                        .parse()
                        .map_err(|_| ServiceError::Invalid(format!("there is no harness {h:?}")))?,
                    None => self
                        .sessions
                        .catalog()
                        .preferred()
                        .unwrap_or(stithy_core::HarnessId::DEFAULT),
                };
                let model = args.get("model").and_then(Value::as_str).map(str::to_owned);
                let session = collections
                    .start_session(
                        &self.sessions,
                        plugins,
                        &user,
                        &c,
                        &plugin,
                        harness,
                        Some(request.to_owned()),
                        model,
                    )
                    .await?;
                Ok(format!(
                    "Started a development session of {plugin} in {} (session {}). Give the person this link to \
                     follow it, as it is: {}. They see the plugin's working copy as it changes; releasing it is theirs, on the plugin's page. \
                     plugin_session_status says how it is doing.",
                    c.name,
                    session.id,
                    link(&c, &plugin, &session)
                ))
            }
            "plugin_session_status" | "send_to_plugin_session" => {
                let id = str_arg(args, "session")?
                    .trim()
                    .parse()
                    .map_err(|_| ServiceError::Invalid("`session` is a session's id".into()))?;
                let session = self.sessions.get(id).await?;
                if session.plugin_id.is_none() || session.user_id != Some(user_id) {
                    return Err(ServiceError::Invalid(
                        "that isn't one of the person's plugin sessions".into(),
                    ));
                }
                if name == "send_to_plugin_session" {
                    self.sessions
                        .send_prompt(&session, str_arg(args, "text")?, true)
                        .await?;
                    return Ok("Sent.".into());
                }
                let last = self.sessions.last_message(session.id).await?.unwrap_or_default();
                let state = match session.state {
                    SessionState::Working | SessionState::Starting => "working",
                    SessionState::Waiting => "waiting for the person (permission or question)",
                    SessionState::Idle => "finished its turn",
                    SessionState::Exited => "ended",
                };
                Ok(format!("It is {state}.\n\nLast message:\n{last}"))
            }
            other => Err(ServiceError::Invalid(format!("unknown tool {other:?}"))),
        }
    }
}
