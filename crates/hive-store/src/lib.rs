//! SQLite store foundation for Hive.

pub mod archive;
pub mod artifacts;
pub mod chat;
pub mod chat_ddl;
pub mod clouds;
pub mod computer_use;
/// Cancellation tokens and capability words live with the executor path
/// (hive-hand-core, ADR-070); the names stay for every caller.
pub use hive_hand_core::ctx;
pub mod daily_cap;
pub mod ddl;
pub mod evolve_ddl;
pub mod filepath;
pub mod forget;
pub mod gojson;
pub use erased_serde;
pub mod harness;
pub mod harness_ddl;
pub mod hooks_ddl;
pub mod kinds;
pub mod legacy;
pub mod mcp_ddl;
pub mod mcp_servers;
pub mod members;
pub use hive_hand_core::needs;
pub mod posts;
pub mod projects;
pub mod pyjson;
pub mod records;
pub mod records_ddl;
pub mod runner_ddl;
pub mod session_tasks;
pub mod settings;
pub mod skills;
pub mod store;
pub mod task_source;
pub mod tasks_ddl;
pub mod tracker_kinds;
pub mod trackers;
pub mod trackers_ddl;
pub mod variants;
pub mod vault;
pub mod vault_ddl;
pub mod voice_activity;
pub mod work_automations;
pub mod work_projects;

pub use archive::*;
pub use chat::*;
pub use chat_ddl::CHAT_DDL;
pub use computer_use::*;
pub use ctx::{CancellationToken, ContextError};
pub use daily_cap::{DAILY_CAP_COUNT_SQL, DAILY_CAP_JOBS_SQL, daily_cap_of};
pub use ddl::{DDL, JOB_COLUMNS};

/// FIFO key for a queued job (table alias `j`). Re-entering the queue starts
/// a new wait. Timestamps have second precision, so break ties by insertion,
/// not the random suffix of a job id. Older imports may have no events.
pub const QUEUE_AT_SQL: &str = "COALESCE((SELECT e.at FROM events e WHERE e.subject = j.id AND e.action IN ('job.add','job.queued','job.requeue') ORDER BY e.seq DESC LIMIT 1), j.created_at)";
pub const QUEUE_SEQ_SQL: &str = "COALESCE((SELECT e.seq FROM events e WHERE e.subject = j.id AND e.action IN ('job.add','job.queued','job.requeue') ORDER BY e.seq DESC LIMIT 1), j.rowid)";

/// The order for a lease or a list of jobs in the queue.
pub fn queue_order_sql() -> String {
    format!("{QUEUE_AT_SQL}, {QUEUE_SEQ_SQL}, j.rowid")
}

pub use evolve_ddl::EVOLVE_DDL;
pub use forget::*;
pub use harness::*;
pub use harness_ddl::{HARNESS_COLUMNS, HARNESS_DDL};
pub use hive_hand_core::vault::Zeroizing;
pub use hooks_ddl::HOOKS_DDL;
pub use kinds::*;
pub use legacy::*;
pub use mcp_ddl::MCP_DDL;
pub use mcp_servers::*;
pub use members::*;
pub use posts::*;
pub use projects::*;
pub use pyjson::*;
pub use records::*;
pub use records_ddl::{RECORDS_DDL, RECORDS_VERSION};
pub use runner_ddl::{RUNNER_COLUMNS, RUNNER_DDL};
pub use session_tasks::{
    SESSION_ORIGIN_PREFIX, SESSION_TASK_PRIORITY, not_session_task, origin_session, session_origin,
    session_task_status,
};
pub use settings::*;
pub use skills::*;
pub use store::*;
pub use task_source::{TASK_SOURCE_PREFIX, task_source_clause, task_source_id, task_source_params};
pub use tasks_ddl::{
    COMPUTE_COLUMNS, LEAD_COLUMNS, MESSAGE_COLUMNS, SCHEDULE_COLUMNS, TASK_COLUMNS, TASKS_DDL,
};
pub use tracker_kinds::*;
pub use trackers::*;
pub use trackers_ddl::TRACKERS_DDL;
pub use variants::*;
pub use vault::{VAULT_KEY_FILE, VAULT_MAX_VALUE, VaultEntry, VaultHolder, brain_holder};
pub use vault_ddl::VAULT_DDL;
pub use work_automations::*;
pub use work_projects::*;

#[cfg(test)]
mod needs_sql_tests;
#[cfg(test)]
pub(crate) mod test_helpers {
    pub(crate) fn serial() -> impl Drop {
        hive_testutil::env_lock()
    }
}
