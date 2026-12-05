//! Hive: issue trackers whose open issues become tasks.
//!
//! [`connector`] reads one tracker (Jira Cloud, Jira Data Center, GitHub,
//! GitLab, Azure DevOps) over HTTP; [`sync`] turns what it read into tasks of
//! a Hive project and keeps each issue tied to its task; [`commands`] is
//! `hive tracker`. Hive only reads: nothing here writes to a tracker.

mod azure;
pub mod commands;
pub mod connector;
mod github;
mod gitlab;
mod http;
mod jira;
pub mod sync;
pub use commands::register;
pub use connector::*;
pub use sync::*;
