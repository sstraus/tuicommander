use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct RunStore {
    db_path: PathBuf,
    pub(super) neutral_projections: std::sync::Arc<
        parking_lot::Mutex<
            std::collections::BTreeMap<String, super::neutral_execution::VerifiedProjection>,
        >,
    >,
}

const SCHEMA: crate::db::Schema = crate::db::Schema {
    name: "workflow runs",
    migrations: &[
        &[super::neutral::SCHEMA],
        &["ALTER TABLE neutral_workflow_runs ADD COLUMN initiating_session TEXT"],
        &["CREATE TABLE neutral_run_mail_intents (
            run_id TEXT NOT NULL,
            event_sequence INTEGER NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('clarification', 'terminal')),
            PRIMARY KEY(run_id, event_sequence),
            FOREIGN KEY(run_id, event_sequence)
                REFERENCES neutral_workflow_events(run_id, sequence) ON DELETE CASCADE
        )"],
        &[
            "ALTER TABLE neutral_run_mail_intents ADD COLUMN settled INTEGER NOT NULL DEFAULT 0",
            "CREATE INDEX neutral_run_mail_pending ON neutral_run_mail_intents(settled)",
        ],
    ],
};

impl RunStore {
    pub(in crate::workflows) fn database_path(&self) -> &Path {
        &self.db_path
    }

    pub fn open() -> Result<Self, String> {
        Self::open_at(&crate::db::path(crate::db::WORKFLOW_RUNS_DB))
    }

    pub(crate) fn open_at(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create workflow run directory: {e}"))?;
        }
        let store = Self {
            db_path: path.to_path_buf(),
            neutral_projections: Default::default(),
        };
        store.connect()?;
        Ok(store)
    }

    pub(super) fn connect(&self) -> Result<Connection, String> {
        crate::db::open_with(&self.db_path, &SCHEMA)
            .map_err(|e| format!("open workflow run store: {e}"))
    }
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
