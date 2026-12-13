use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(transparent)]
pub struct UserId(pub Uuid);

impl UserId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for UserId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A validated login name: 1–64 chars of `[a-z0-9._-]`, starting with a letter or digit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(transparent)]
pub struct Username(String);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UsernameError {
    #[error("username must be 1–64 characters")]
    Length,
    #[error("username may only contain a-z, 0-9, '.', '_' and '-', and must start with a letter or digit")]
    Characters,
}

impl Username {
    pub fn parse(raw: &str) -> Result<Self, UsernameError> {
        let name = raw.trim().to_ascii_lowercase();
        if name.is_empty() || name.len() > 64 {
            return Err(UsernameError::Length);
        }
        let mut chars = name.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
        let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !(first_ok && rest_ok) {
            return Err(UsernameError::Characters);
        }
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Username {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct User {
    pub id: UserId,
    pub username: Username,
    /// Shown instead of the username where set.
    pub display_name: Option<String>,
    pub is_admin: bool,
    /// Disabled users cannot log in; their projects and memberships stay.
    pub disabled: bool,
    /// A service account: never signs in; plugins act as it, automations
    /// run as it.
    #[serde(default)]
    pub service: bool,
    pub created_at: i64,
}

/// Cleans up a display name: trimmed, at most 80 characters, None when empty.
pub fn clean_display_name(raw: Option<&str>) -> Option<String> {
    let name: String = raw?.trim().chars().filter(|c| !c.is_control()).take(80).collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_normalizes_and_validates() {
        assert_eq!(Username::parse(" Alice ").unwrap().as_str(), "alice");
        assert_eq!(Username::parse("a.b_c-1").unwrap().as_str(), "a.b_c-1");
        assert_eq!(Username::parse(""), Err(UsernameError::Length));
        assert_eq!(Username::parse("-x"), Err(UsernameError::Characters));
        assert_eq!(Username::parse("a b"), Err(UsernameError::Characters));
        assert_eq!(Username::parse(&"a".repeat(65)), Err(UsernameError::Length));
    }
}
