//! What every flow shares, a task's workflow and a project's automation
//! alike. The two engines move here piece by piece.

pub mod agent;
pub mod checks;
pub mod command;
pub mod gates;
pub mod vars;

pub use vars::FlowVars;
