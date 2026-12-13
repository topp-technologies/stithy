//! Runners: where agents run and as whom. Only people's runners:
//! `stithyd runner connect` on a machine, as its person (or a service
//! paired to them), connected over a WebSocket. The daemon never starts
//! agents on its own account, nor a runner.

pub mod checkout;
pub mod config;
pub mod connected;
pub mod direnv;
pub mod hub;
pub mod local;
pub mod paths;
pub mod protocol;
pub mod serve;
pub mod wire;

use std::sync::Arc;

use stithy_core::{Runner, User, UserId};

pub use local::LocalRunner;

/// People's runners: which one a person's agents run on.
pub trait Accounts: Send + Sync {
    /// The runner of an account (a runner's id); one that refuses
    /// everything for an account that is no runner (any more).
    fn runner(&self, account: &str) -> Arc<dyn Runner>;
    /// The account a person's agents run on unless they pick another.
    fn default_of(&self, user: &User) -> Option<String>;
    /// Whose runner an account is.
    fn owner(&self, account: &str) -> Option<UserId>;
    /// The runner's name ("C's laptop") and whether it is connected.
    fn describe(&self, account: &str) -> Option<(String, bool)>;
}

/// All runners of the daemon: people's.
pub struct Runners {
    accounts: Arc<dyn Accounts>,
}

impl Runners {
    pub fn new(accounts: Arc<dyn Accounts>) -> Self {
        Self { accounts }
    }

    /// The runner for an account; for none, one that refuses everything
    /// and says to connect a machine.
    pub fn get(&self, account: Option<&str>) -> Arc<dyn Runner> {
        self.accounts.runner(account.unwrap_or_default())
    }

    /// The account the user's agents run on by default: `None` while they
    /// have no runner.
    pub fn account_of(&self, user: &User) -> Option<String> {
        self.accounts.default_of(user)
    }

    /// Whose an account is.
    pub fn owner(&self, account: &str) -> Option<UserId> {
        self.accounts.owner(account)
    }

    /// The name of the runner a person's agents run on by default.
    pub fn default_name(&self, user: &User) -> Option<String> {
        self.account_of(user)
            .and_then(|a| self.describe(&a))
            .map(|(name, _)| name)
    }

    /// "C's laptop", and whether it is online.
    pub fn describe(&self, account: &str) -> Option<(String, bool)> {
        self.accounts.describe(account)
    }
}

/// One runner for everybody, for unit tests of services: its person is
/// the `UserId`.
#[cfg(test)]
pub struct Everyone(pub Arc<dyn Runner>, pub UserId);

#[cfg(test)]
impl Accounts for Everyone {
    fn runner(&self, _: &str) -> Arc<dyn Runner> {
        self.0.clone()
    }
    fn default_of(&self, _: &User) -> Option<String> {
        Some("here".into())
    }
    fn owner(&self, _: &str) -> Option<UserId> {
        Some(self.1)
    }
    fn describe(&self, _: &str) -> Option<(String, bool)> {
        Some(("This machine".into(), true))
    }
}
