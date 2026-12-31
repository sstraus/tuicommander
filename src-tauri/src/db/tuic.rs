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
        &[crate::bots::SCHEMA],
        &[
            crate::bots::history::HISTORY_SCHEMA,
            "CREATE TABLE bot_runtime (
 bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
 launch_json TEXT, refusal TEXT, fault TEXT, usage_day INTEGER NOT NULL DEFAULT 0,
 daily_usd REAL NOT NULL DEFAULT 0);
 CREATE TABLE bot_session_cost (
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 session_id TEXT NOT NULL, usd REAL NOT NULL, PRIMARY KEY(bot_id,session_id));",
        ],
        &[crate::bots::work::WORK_SCHEMA],
        &[
            "UPDATE bots SET document_json=json_remove(document_json,'$.dailyBudget')",
            "UPDATE bot_runtime SET refusal=NULL WHERE refusal='Bot daily USD budget is exhausted'",
            "DROP TABLE bot_session_cost",
            "ALTER TABLE bot_runtime DROP COLUMN usage_day",
            "ALTER TABLE bot_runtime DROP COLUMN daily_usd",
        ],
        &[crate::bots::questions::SCHEMA],
        &[crate::automations::webhook::SCHEMA],
        &[crate::custom_mods::SCHEMA],
        &[
            "CREATE INDEX bot_history_connection_sequence ON bot_history(bot_id,json_extract(entry_json,'$.event.connectionId'),json_extract(entry_json,'$.event.sequence') DESC)",
            "CREATE INDEX bot_history_connection_turn ON bot_history(bot_id,json_extract(entry_json,'$.event.connectionId'),json_extract(entry_json,'$.event.turnId'),json_extract(entry_json,'$.event.event.kind'),seq DESC)",
            "CREATE INDEX bot_history_session_turn ON bot_history(bot_id,session_id,json_extract(entry_json,'$.event.turnId'),json_extract(entry_json,'$.event.event.kind'),seq DESC)",
            "CREATE INDEX bot_requests_hand_path ON bot_requests(json_extract(source_json,'$.handPath'),id DESC)",
        ],
        &["ALTER TABLE bot_runtime ADD COLUMN launch_stale INTEGER NOT NULL DEFAULT 0"],
        &[crate::secrets::vault_uses::SCHEMA],
        &[
            "ALTER TABLE bot_questions ADD COLUMN options TEXT NOT NULL DEFAULT '[]'",
            crate::telegram::questions::SCHEMA,
        ],
        &["ALTER TABLE bot_questions ADD COLUMN delivery TEXT"],
        &[crate::telegram::kept::SCHEMA],
        &[crate::bots::KEEP_LAST_FOLDER],
    ],
};
