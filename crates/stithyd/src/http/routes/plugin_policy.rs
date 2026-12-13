//! The plugin policy: which plugins may be added and run
//! (signed by a key the organisation trusts, on a list of ids, people's own
//! at all), the most plugins for everyone and people's own may be allowed,
//! and the projects where only plugins for everyone run. The admins set it
//! in Settings → Plugins → Policy; the plugin service asks it.

use std::sync::Arc;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::ServiceError;
use crate::services::plugins::package;
use crate::services::plugins::rules::{Offered, PluginRules};
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use stithy_core::ProjectId;
use stithy_core::plugin::{ApiScope, Permissions};
use ts_rs::TS;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/plugin-policy", get(show).put(save))
        .route("/plugin-audit", get(audit))
        .route("/plugin-audit.csv", get(audit_csv))
}

/// A key whose signatures the organisation trusts.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SigningKey {
    pub name: String,
    /// The public key: base64 of its 32 bytes, as `stithyd plugin key` prints it.
    pub key: String,
    /// "4F2A…91C0", filled in when shown.
    #[serde(default, skip_deserializing)]
    pub fingerprint: String,
}

/// A catalog of the organisation's, at an address, signed by its key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct CompanyCatalog {
    pub name: String,
    /// `https://…`: where `index.json` and `index.json.sig` are.
    pub url: String,
    /// The public key it is signed by, as `stithyd plugin key` prints it.
    pub key: String,
    /// "4F2A…91C0", filled in when shown.
    #[serde(default, skip_deserializing)]
    pub fingerprint: String,
}

/// Which other sites plugins may be allowed to reach.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Whatever they ask and are allowed.
    #[default]
    Any,
    /// Only the hosts listed.
    Listed,
    /// None.
    No,
}

/// The most plugins may be allowed.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(rename = "PluginCap")]
pub struct Cap {
    pub reach: Reach,
    /// With `Listed`: the hosts (`*.example.com` for its subdomains).
    #[serde(default)]
    pub hosts: Vec<String>,
    pub private_network: bool,
    /// The most data each may keep, in MiB; none: what it asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub storage_mib: Option<u32>,
    /// Change tasks (`tasks.write`).
    pub change_tasks: bool,
    /// Start, prompt and stop agents (`agents.start`, `agents.drive`).
    pub agents: bool,
    /// Change worktrees and code (`code.write`).
    pub code: bool,
}

impl Default for Cap {
    fn default() -> Self {
        Self {
            reach: Reach::Any,
            hosts: Vec::new(),
            private_network: true,
            storage_mib: None,
            change_tasks: true,
            agents: true,
            code: true,
        }
    }
}

impl Cap {
    fn cut(&self, granted: &Permissions) -> Permissions {
        let listed = Permissions {
            http: self.hosts.clone(),
            ..Permissions::default()
        };
        let mut out = granted.clone();
        out.http = match self.reach {
            Reach::Any => granted.http.clone(),
            Reach::No => Vec::new(),
            Reach::Listed => granted
                .http
                .iter()
                .filter(|h| self.hosts.contains(h) || (!h.starts_with('*') && listed.allows_host(h)))
                .cloned()
                .collect(),
        };
        out.private_network = granted.private_network && self.private_network;
        if let Some(mib) = self.storage_mib {
            out.storage_kib = granted.storage_kib.min(mib.saturating_mul(1024));
        }
        out.api.retain(|s| match s {
            ApiScope::TasksWrite => self.change_tasks,
            ApiScope::AgentsStart | ApiScope::AgentsDrive => self.agents,
            ApiScope::CodeWrite => self.code,
            _ => true,
        });
        out
    }
}

/// The organisation's rules for plugins.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginPolicy {
    /// Only plugins signed by one of `keys` (those that came with Stithy too are trusted).
    pub signed_only: bool,
    #[serde(default)]
    pub keys: Vec<SigningKey>,
    /// Only these plugins (by id), whoever signed them; none: any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub only: Option<Vec<String>>,
    /// People may add plugins for themselves.
    pub own_plugins: bool,
    /// Plugins for everyone may bring harnesses, trackers, channels, steps and gates.
    pub kinds: bool,
    pub everyone: Cap,
    pub own: Cap,
    /// Projects where only plugins for everyone run, never people's own.
    #[serde(default)]
    pub restricted: Vec<ProjectId>,
    /// The organisation's catalogs, beside Stithy's.
    #[serde(default)]
    pub catalogs: Vec<CompanyCatalog>,
    /// No update is installed by itself: an admin approves each.
    #[serde(default)]
    pub approve_updates: bool,
    /// Plugins kept at their version (by id): updated only by hand.
    #[serde(default)]
    pub pinned: Vec<String>,
}

impl Default for PluginPolicy {
    fn default() -> Self {
        Self {
            signed_only: false,
            keys: Vec::new(),
            only: None,
            own_plugins: true,
            kinds: true,
            everyone: Cap::default(),
            own: Cap::default(),
            restricted: Vec::new(),
            catalogs: Vec::new(),
            approve_updates: false,
            pinned: Vec::new(),
        }
    }
}

/// The policy as the plugin service asks it, while the license has it.
pub struct Rules(pub PluginPolicy);

impl PluginRules for Rules {
    fn refuses(&self, offered: &Offered<'_>) -> Option<String> {
        let policy = &self.0;
        if offered.trusted {
            return None;
        }
        let m = offered.manifest;
        if offered.own && !policy.own_plugins {
            return Some("people may not add plugins for themselves".into());
        }
        if let Some(only) = &policy.only
            && !only.contains(&m.id)
        {
            return Some(format!("“{}” isn't one of the plugins allowed", m.id));
        }
        if policy.signed_only {
            let signed = match (offered.digest, offered.signature) {
                (Some(d), Some(s)) => policy.keys.iter().any(|k| package::verify(d, s, &k.key)),
                _ => false,
            };
            if !signed {
                return Some("it isn't signed by a key the organisation trusts".into());
            }
        }
        if !offered.own
            && !policy.kinds
            && (m.harness || m.tracker.is_some() || m.channel.is_some() || !m.kinds.is_empty())
        {
            return Some("plugins may not bring harnesses, trackers, notification channels, steps or gates".into());
        }
        None
    }

    fn cut(&self, granted: &Permissions, own: bool) -> Permissions {
        if own { &self.0.own } else { &self.0.everyone }.cut(granted)
    }

    fn without_own(&self, project: Option<ProjectId>) -> bool {
        !self.0.own_plugins || project.is_some_and(|p| self.0.restricted.contains(&p))
    }

    fn audits(&self) -> bool {
        true
    }

    fn catalogs(&self) -> Vec<(String, String)> {
        self.0.catalogs.iter().map(|c| (c.url.clone(), c.key.clone())).collect()
    }

    fn holds_update(&self, id: &str) -> Option<stithy_core::catalog::Wait> {
        use stithy_core::catalog::Wait;
        if self.0.pinned.iter().any(|p| p == id) {
            Some(Wait::Pinned)
        } else if self.0.approve_updates {
            Some(Wait::Approval)
        } else {
            None
        }
    }
}

/// The policy kept, or the default (everything allowed).
pub async fn load(state: &AppState) -> Result<PluginPolicy, ApiError> {
    let raw = state.store().plugins().policy().await.map_err(ServiceError::from)?;
    Ok(match raw {
        Some(json) => {
            serde_json::from_str(&json).map_err(|e| ApiError::Internal(anyhow::anyhow!("plugin policy: {e}")))?
        }
        None => PluginPolicy::default(),
    })
}

/// How long the audit is kept.
const KEEP_DAYS: i64 = 180;

/// At the start: the plugin service takes the policy kept; once a day the
/// audit forgets what is older than 180 days.
pub fn start(state: &AppState) {
    let pruning = state.clone();
    tokio::spawn(async move {
        loop {
            let before = stithy_core::now_unix() - KEEP_DAYS * 86_400;
            let day = day_of(before);
            if let Err(e) = pruning.store().plugins().audit_prune(before, &day).await {
                tracing::warn!(error = %e, "forgetting old plugin audit lines");
            }
            tokio::time::sleep(std::time::Duration::from_secs(86_400)).await;
        }
    });
    let state = state.clone();
    tokio::spawn(async move {
        match load(&state).await {
            Ok(policy) => {
                if let Err(e) = state.plugins().set_rules(Arc::new(Rules(policy))).await {
                    tracing::warn!(error = %e, "the plugin policy couldn't be applied");
                }
            }
            Err(e) => tracing::warn!(error = ?e, "the plugin policy couldn't be read"),
        }
    });
}

fn shown(mut policy: PluginPolicy) -> PluginPolicy {
    for k in &mut policy.keys {
        k.fingerprint = package::fingerprint(&k.key).unwrap_or_default();
    }
    for c in &mut policy.catalogs {
        c.fingerprint = package::fingerprint(&c.key).unwrap_or_default();
    }
    policy
}

async fn admin(current: &CurrentUser) -> Result<(), ApiError> {
    if current.user.is_admin {
        Ok(())
    } else {
        Err(ApiError::Denied("Only admins set the plugin policy.".into()))
    }
}

async fn show(State(state): State<AppState>, current: CurrentUser) -> Result<Json<PluginPolicy>, ApiError> {
    admin(&current).await?;
    Ok(Json(shown(load(&state).await?)))
}

/// The policy saved, and the plugins it turned off.
#[derive(Debug, Serialize, TS)]
pub struct PolicySaved {
    pub policy: PluginPolicy,
    /// The names of the plugins turned off because the policy doesn't allow them.
    pub turned_off: Vec<String>,
}

async fn save(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(mut policy): ApiJson<PluginPolicy>,
) -> Result<Json<PolicySaved>, ApiError> {
    admin(&current).await?;
    for k in &mut policy.keys {
        k.name = k.name.trim().to_owned();
        k.key = k.key.trim().to_owned();
        if package::fingerprint(&k.key).is_none() {
            return Err(ApiError::BadRequest(format!(
                "The key “{}” isn't a public key as `stithyd plugin key` prints it.",
                k.name
            )));
        }
    }
    if policy.signed_only && policy.keys.is_empty() {
        return Err(ApiError::BadRequest(
            "Add a key the organisation trusts, or allow unsigned plugins.".into(),
        ));
    }
    for c in &mut policy.catalogs {
        c.name = c.name.trim().to_owned();
        c.url = c.url.trim().trim_end_matches('/').to_owned();
        c.key = c.key.trim().to_owned();
        if !c.url.starts_with("https://") {
            return Err(ApiError::BadRequest(format!(
                "The catalog “{}” isn't at an https:// address.",
                c.name
            )));
        }
        if package::fingerprint(&c.key).is_none() {
            return Err(ApiError::BadRequest(format!(
                "The catalog “{}”'s key isn't a public key as `stithyd plugin key` prints it.",
                c.name
            )));
        }
    }
    policy.pinned.retain(|id| !id.trim().is_empty());
    policy.everyone.hosts.retain(|h| !h.trim().is_empty());
    policy.own.hosts.retain(|h| !h.trim().is_empty());
    if let Some(only) = &mut policy.only {
        only.retain(|id| !id.trim().is_empty());
    }
    let before = load(&state).await?;
    let json = serde_json::to_string(&policy).map_err(|e| ApiError::Internal(e.into()))?;
    state
        .store()
        .plugins()
        .set_policy(&json, Some(current.user.id), stithy_core::now_unix())
        .await
        .map_err(ServiceError::from)?;
    let off = state.plugins().set_rules(Arc::new(Rules(policy.clone()))).await?;
    let names: std::collections::HashMap<_, _> = state
        .store()
        .projects()
        .list_all()
        .await
        .map_err(ServiceError::from)?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let project = |id: &ProjectId| names.get(id).cloned().unwrap_or_else(|| "a removed project".into());
    state
        .plugins()
        .record_policy(Some(current.user.id), changes(&before, &policy, &project))
        .await;
    let mut turned_off = Vec::new();
    for id in off {
        state
            .plugins()
            .record_grant(&id, Some(current.user.id), "Turned off by the plugin policy".into())
            .await;
        if let Ok(p) = state.plugins().get(&id).await {
            turned_off.push(p.manifest.name);
        }
    }
    Ok(Json(PolicySaved {
        policy: shown(policy),
        turned_off,
    }))
}

fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

fn yes_no(v: bool) -> &'static str {
    if v { "yes" } else { "no" }
}

fn reach_words(c: &Cap) -> String {
    match c.reach {
        Reach::Any => "what they ask".into(),
        Reach::No => "none".into(),
        Reach::Listed if c.hosts.is_empty() => "listed hosts (none listed)".into(),
        Reach::Listed => format!("only {}", c.hosts.join(", ")),
    }
}

fn storage_words(c: &Cap) -> String {
    match c.storage_mib {
        None => "what they ask".into(),
        Some(m) => format!("at most {m} MiB"),
    }
}

/// What changed from `before` to `after`, in words for the audit:
/// "only signed plugins: on; added the key platform; change tasks, for everyone: no".
fn changes(before: &PluginPolicy, after: &PluginPolicy, project: &dyn Fn(&ProjectId) -> String) -> String {
    let mut out: Vec<String> = Vec::new();
    if before.signed_only != after.signed_only {
        out.push(format!("only signed plugins: {}", on_off(after.signed_only)));
    }
    for k in after
        .keys
        .iter()
        .filter(|k| !before.keys.iter().any(|b| b.key == k.key))
    {
        out.push(format!("added the key {}", k.name));
    }
    for k in before
        .keys
        .iter()
        .filter(|k| !after.keys.iter().any(|a| a.key == k.key))
    {
        out.push(format!("removed the key {}", k.name));
    }
    match (&before.only, &after.only) {
        (None, Some(ids)) => out.push(format!("only these plugins: {}", ids.join(", "))),
        (Some(_), None) => out.push("any plugin, not only those listed".into()),
        (Some(b), Some(a)) if b != a => out.push(format!("only these plugins: {}", a.join(", "))),
        _ => {}
    }
    for c in after.catalogs.iter().filter(|c| !before.catalogs.contains(c)) {
        out.push(format!("added the catalog {} ({})", c.name, c.url));
    }
    for c in before.catalogs.iter().filter(|c| !after.catalogs.contains(c)) {
        out.push(format!("removed the catalog {}", c.name));
    }
    if before.approve_updates != after.approve_updates {
        out.push(format!("each update approved: {}", yes_no(after.approve_updates)));
    }
    if before.pinned != after.pinned {
        out.push(if after.pinned.is_empty() {
            "no plugin pinned".to_owned()
        } else {
            format!("pinned: {}", after.pinned.join(", "))
        });
    }
    if before.own_plugins != after.own_plugins {
        out.push(format!("people add their own: {}", yes_no(after.own_plugins)));
    }
    if before.kinds != after.kinds {
        out.push(format!(
            "harnesses, trackers, channels, steps and gates: {}",
            yes_no(after.kinds)
        ));
    }
    for (whose, b, a) in [
        ("for everyone", &before.everyone, &after.everyone),
        ("a person's own", &before.own, &after.own),
    ] {
        if reach_words(b) != reach_words(a) {
            out.push(format!("other sites, {whose}: {}", reach_words(a)));
        }
        if b.private_network != a.private_network {
            out.push(format!("private networks, {whose}: {}", yes_no(a.private_network)));
        }
        if b.storage_mib != a.storage_mib {
            out.push(format!("keep data, {whose}: {}", storage_words(a)));
        }
        if b.change_tasks != a.change_tasks {
            out.push(format!("change tasks, {whose}: {}", yes_no(a.change_tasks)));
        }
        if b.agents != a.agents {
            out.push(format!("start, prompt, stop agents, {whose}: {}", yes_no(a.agents)));
        }
        if b.code != a.code {
            out.push(format!("change worktrees and code, {whose}: {}", yes_no(a.code)));
        }
    }
    for p in after.restricted.iter().filter(|p| !before.restricted.contains(p)) {
        out.push(format!("restricted: {}", project(p)));
    }
    for p in before.restricted.iter().filter(|p| !after.restricted.contains(p)) {
        out.push(format!("no longer restricted: {}", project(p)));
    }
    if out.is_empty() {
        "Saved the plugin policy unchanged".into()
    } else {
        let mut words = out.join("; ");
        if let Some(first) = words.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        words
    }
}

/// YYYY-MM-DD (UTC) of a time.
fn day_of(at: i64) -> String {
    jiff::Timestamp::from_second(at)
        .map(|t| t.strftime("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

#[derive(Debug, Deserialize, TS)]
pub struct AuditQuery {
    /// The last so many days (1–180); 7 when left out.
    #[serde(default)]
    #[ts(optional)]
    pub days: Option<i64>,
}

/// One line of what plugins did, with names.
#[derive(Debug, Serialize, TS)]
pub struct AuditRow {
    pub at: i64,
    /// Its id; none: the line is about no one plugin (the policy).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Its name, or its id once removed; "" for none.
    pub plugin_name: String,
    /// Whom it acted as, or who did it; "the server" for none.
    pub actor: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<stithy_core::UserId>,
    pub kind: stithy_core::plugin::AuditKind,
    pub what: String,
    /// The project's name; "" for none.
    pub project: String,
    pub result: String,
}

/// Reads through a plugin on a day, with names.
#[derive(Debug, Serialize, TS)]
pub struct AuditReadRow {
    pub day: String,
    pub plugin: String,
    pub plugin_name: String,
    pub actor: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<stithy_core::UserId>,
    pub project: String,
    pub count: i64,
}

/// What plugins did in the last days.
#[derive(Debug, Serialize, TS)]
pub struct PluginAudit {
    pub lines: Vec<AuditRow>,
    pub reads: Vec<AuditReadRow>,
    pub keep_days: i64,
}

const MAX_LINES: i64 = 5000;

async fn audit_of(state: &AppState, days: Option<i64>) -> Result<PluginAudit, ApiError> {
    let days = days.unwrap_or(7).clamp(1, KEEP_DAYS);
    let since = stithy_core::now_unix() - days * 86_400;
    let store = state.store();
    let lines = store
        .plugins()
        .audit_lines(since, MAX_LINES)
        .await
        .map_err(ServiceError::from)?;
    let reads = store
        .plugins()
        .audit_reads(&day_of(since))
        .await
        .map_err(ServiceError::from)?;
    let users: std::collections::HashMap<_, _> = store
        .users()
        .list()
        .await
        .map_err(ServiceError::from)?
        .into_iter()
        .map(|u| (u.id, u.display_name.unwrap_or_else(|| u.username.to_string())))
        .collect();
    let projects: std::collections::HashMap<_, _> = store
        .projects()
        .list_all()
        .await
        .map_err(ServiceError::from)?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let plugins: std::collections::HashMap<_, _> = state
        .plugins()
        .list()
        .await?
        .into_iter()
        .map(|p| (p.manifest.id, p.manifest.name))
        .collect();
    let plugin_name = |id: &str| plugins.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let actor = |id: Option<stithy_core::UserId>| match id {
        Some(u) => users.get(&u).cloned().unwrap_or_else(|| "a former user".into()),
        None => "the server".into(),
    };
    let project = |id: Option<ProjectId>| {
        id.map(|p| projects.get(&p).cloned().unwrap_or_else(|| "a removed project".into()))
            .unwrap_or_default()
    };
    Ok(PluginAudit {
        lines: lines
            .into_iter()
            .map(|l| AuditRow {
                at: l.at,
                plugin_name: l.plugin.as_deref().map(plugin_name).unwrap_or_default(),
                plugin: l.plugin,
                actor: actor(l.actor),
                actor_id: l.actor,
                kind: l.kind,
                what: l.what,
                project: project(l.project),
                result: l.result,
            })
            .collect(),
        reads: reads
            .into_iter()
            .map(|r| AuditReadRow {
                day: r.day,
                plugin_name: plugin_name(&r.plugin),
                plugin: r.plugin,
                actor: actor(r.actor),
                actor_id: r.actor,
                project: project(r.project),
                count: r.count,
            })
            .collect(),
        keep_days: KEEP_DAYS,
    })
}

async fn audit(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<AuditQuery>,
) -> Result<Json<PluginAudit>, ApiError> {
    admin(&current).await?;
    Ok(Json(audit_of(&state, q.days).await?))
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// The same as CSV: the lines, then the reads counted per day.
async fn audit_csv(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<AuditQuery>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse as _;

    admin(&current).await?;
    let audit = audit_of(&state, q.days).await?;
    let mut out = String::from("when,plugin,as,kind,what,where,result,count\n");
    for l in &audit.lines {
        let when = jiff::Timestamp::from_second(l.at)
            .map(|t| t.to_string())
            .unwrap_or_default();
        let row = [
            &when,
            &l.plugin_name,
            &l.actor,
            l.kind.as_str(),
            &l.what,
            &l.project,
            &l.result,
            "",
        ];
        out.push_str(&row.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    for r in &audit.reads {
        let count = r.count.to_string();
        let row = [&r.day, &r.plugin_name, &r.actor, "read", "", &r.project, "done", &count];
        out.push_str(&row.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                axum::http::header::CONTENT_DISPOSITION,
                "attachment; filename=\"plugin-audit.csv\"",
            ),
        ],
        out,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_storage_cap_is_what_they_ask_or_at_most_some_mib() {
        let asked = Permissions {
            storage_kib: 4096,
            ..Permissions::default()
        };
        assert_eq!(Cap::default().cut(&asked).storage_kib, 4096, "no cap: what they ask");
        let cap = Cap {
            storage_mib: Some(1),
            ..Cap::default()
        };
        assert_eq!(cap.cut(&asked).storage_kib, 1024);
        let small = Permissions {
            storage_kib: 64,
            ..Permissions::default()
        };
        assert_eq!(cap.cut(&small).storage_kib, 64);
    }
}
