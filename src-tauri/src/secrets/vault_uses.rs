//! The register of saved-key uses in `tuic.sqlite3`: when, which key, from
//! which session and for which command. It never holds a value; rows go after 90 days.
use super::*;
use rusqlite::params;
use std::path::Path;

pub(crate) const SCHEMA: &str = "CREATE TABLE vault_uses (
 id INTEGER PRIMARY KEY, used_ms INTEGER NOT NULL, key_name TEXT NOT NULL,
 session_id TEXT, argv TEXT NOT NULL, cwd TEXT NOT NULL);
 CREATE INDEX vault_uses_key ON vault_uses(key_name, used_ms);";

pub(crate) const RETENTION_DAYS: u32 = 90;
/// Enough to recognize a command; one argv may be 1 MiB.
const ARGV_CHARS: usize = 4096;

/// One row per key, written before the command starts. A local client without a
/// TUIC session has no session id.
pub(super) fn record<'a>(
    path: &Path,
    keys: impl Iterator<Item = &'a String>,
    session: Option<&str>,
    argv: &[String],
    cwd: &str,
    needles: &[Zeroizing<String>],
) -> Result<(), String> {
    let argv = serde_json::to_string(argv).map_err(|_| "The command is not text")?;
    let argv: String = mask::mask(&argv, needles)
        .chars()
        .take(ARGV_CHARS)
        .collect();
    let mut conn = crate::db::open_with(path, &crate::db::TUIC_SCHEMA)?;
    let write = |tx: &rusqlite::Transaction<'_>| -> rusqlite::Result<()> {
        for name in keys {
            tx.execute(
                "INSERT INTO vault_uses
                 (used_ms, key_name, session_id, argv, cwd) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![crate::db::retention::now_ms(), name, session, argv, cwd,],
            )?;
        }
        Ok(())
    };
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    write(&tx).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// Newest use per key.
#[derive(Default)]
pub(super) struct LastUses(BTreeMap<String, i64>);

impl LastUses {
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        let conn = crate::db::open_with(path, &crate::db::TUIC_SCHEMA)?;
        let newest = || -> rusqlite::Result<BTreeMap<String, i64>> {
            conn.prepare("SELECT key_name, MAX(used_ms) FROM vault_uses GROUP BY key_name")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        };
        newest().map(Self).map_err(|e| e.to_string())
    }

    /// Uses of a deleted key with the same name do not count.
    pub(super) fn key(&self, name: &str, created_ms: i64) -> Option<i64> {
        self.0.get(name).copied().filter(|used| *used >= created_ms)
    }
}

pub(crate) fn expire(path: &Path, cutoff_ms: i64) -> Result<usize, String> {
    crate::db::open_with(path, &crate::db::TUIC_SCHEMA)?
        .execute("DELETE FROM vault_uses WHERE used_ms < ?1", [cutoff_ms])
        .map_err(|e| e.to_string())
}
