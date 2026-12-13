//! The Stithy daemon as a library, for its binary and its tests.

pub mod acp_bridge;
pub mod acp_demo_agent;
pub mod acp_hold;
pub mod auth;
pub mod cli;
pub mod config;
pub mod demo_agent;
pub mod hook;
pub mod http;
pub mod local_http;
pub mod mcp;
pub mod mcp_client;
pub mod runner;
pub mod service;
pub mod services;
pub mod terminal;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

/// Runs the command line, as `stithyd` does.
pub async fn main() -> anyhow::Result<()> {
    cli::main().await
}
