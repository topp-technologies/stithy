//! What the company trackers' plugins do (`tracker-jira-server`,
//! `tracker-bitbucket`): the trackers companies run themselves, as
//! importers over the host's HTTP, like the core's in `stithy-trackers`.

mod bitbucket;
mod jira_server;

pub use bitbucket::Bitbucket;
pub use jira_server::jira as jira_server;
