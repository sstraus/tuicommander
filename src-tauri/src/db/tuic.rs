//! The schema of `tuic.sqlite3`: every durable store, one migration list.
//!
//! Append a migration to change the layout; never edit a shipped one.

use super::Schema;

/// Daily MCP usage rollup in `tuic.sqlite3`.
// Keep schema ownership below its request adapters; SQL is unchanged.
const MCP_USAGE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS mcp_usage_daily (
   day               TEXT NOT NULL,
   client            TEXT NOT NULL,
   role              TEXT NOT NULL,
   tool              TEXT NOT NULL,
   action            TEXT NOT NULL,
   calls             INTEGER NOT NULL,
   app_errors        INTEGER NOT NULL,
   invalid_arguments INTEGER NOT NULL,
   bytes_hist        TEXT NOT NULL,
   bytes_max         INTEGER NOT NULL,
   catalogue_bytes   INTEGER NOT NULL,
   PRIMARY KEY (day, client, role, tool, action)
 ) WITHOUT ROWID;";

pub(crate) const TUIC_SCHEMA: Schema = Schema {
    name: "tuic",
    migrations: &[
        &[
            crate::stories::STORY_SCHEMA,
            crate::stories::EXTERNAL_LEDGER_SCHEMA,
            crate::stories::INGEST_SCHEMA,
            crate::workflows::activity_preset::SCHEMA,
            crate::workflows::reusable_operation::SCHEMA,
            crate::workflows::neutral_api::drafts::SCHEMA,
            crate::workflows::neutral_publication::SCHEMA,
            crate::workflows::trigger_bindings::SCHEMA,
            crate::launch_service::transaction::SCHEMA,
            MCP_USAGE_SCHEMA,
        ],
        &[crate::work_item_visits::SCHEMA],
        &[crate::launch_service::transaction::WORKER_REPORT_SCHEMA],
        &[crate::worktree_policy::SCHEMA],
        &[crate::timeline::SCHEMA],
        &[crate::timeline::DEDUP_SCHEMA],
        &[
            crate::launch_service::transaction::WORKER_RUN_SCHEMA,
            crate::timeline::ACKNOWLEDGE_SCHEMA,
        ],
    ],
};
