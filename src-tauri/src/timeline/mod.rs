//! The bell timeline: what already happened, one row per event.
//!
//! The sidebar Agents section owns live state; the bell owns history. Rows come
//! from two places, merged newest first by [`list`]:
//!
//! - `timeline_events` in `tuic.sqlite3`: agent completions, git and worktree
//!   operations, PR events and plugin messages. Rows older than
//!   `retention.timeline_days` are deleted, including those of closed terminals.
//! - the progress journal and the workflow run summaries, read where they live
//!   (see [`sources`]), so a blocked or delegated entry and a run outcome are
//!   never copied into a second store.
//!
//! Acknowledgment only clears the system badge; it never removes history.

pub(crate) mod api;
mod sources;
#[cfg(test)]
mod tests;

use std::path::Path;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

pub(crate) use api::{endpoint_acknowledge, endpoint_list, endpoint_record};
pub(crate) use sources::{record_agent_finished, record_pr_transition};

/// `timeline_events` in `tuic.sqlite3`.
pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS timeline_events (
   id        INTEGER PRIMARY KEY AUTOINCREMENT,
   ts_ms     INTEGER NOT NULL,
   category  TEXT NOT NULL,
   kind      TEXT NOT NULL,
   title     TEXT NOT NULL,
   text      TEXT NOT NULL,
   detail    TEXT,
   repo_path TEXT,
   link_kind TEXT,
   link_ref  TEXT
);
CREATE INDEX IF NOT EXISTS timeline_events_ts ON timeline_events (ts_ms);";

/// Idempotent recording: a row with a `dedup_key` exists once, however many
/// clients record it (migration 6).
pub(crate) const DEDUP_SCHEMA: &str = "ALTER TABLE timeline_events ADD COLUMN dedup_key TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS timeline_events_dedup
   ON timeline_events (dedup_key) WHERE dedup_key IS NOT NULL;";

pub(crate) const ACKNOWLEDGE_SCHEMA: &str =
    "ALTER TABLE timeline_events ADD COLUMN acknowledged INTEGER NOT NULL DEFAULT 0;
CREATE INDEX timeline_pending_errors ON timeline_events (id)
    WHERE category = 'system' AND kind = 'system-error' AND acknowledged = 0;";

pub(crate) fn pending_errors(path: &Path) -> Result<u32, String> {
    open(path)?.query_row(
        "SELECT COUNT(*) FROM timeline_events WHERE category = 'system' AND kind = 'system-error' AND acknowledged = 0",
        [], |row| row.get(0),
    ).map_err(|error| error.to_string())
}

pub(crate) fn acknowledge(path: &Path, id: i64) -> Result<(), String> {
    open(path)?.execute(
        "UPDATE timeline_events SET acknowledged = 1 WHERE id = ?1 AND category = 'system' AND kind = 'system-error'",
        [id],
    ).map(|_| ()).map_err(|error| error.to_string())
}

/// `system` rows (toasts, notices) show under All only: the bell has no filter for them.
pub(crate) const CATEGORIES: [&str; 5] = ["agents", "workflows", "git", "plugins", "system"];
const DEFAULT_LIMIT: usize = 200;
const MAX_LIMIT: usize = 500;

/// Where a row leads when clicked. `kind` is `terminal` (a session id),
/// `workflow-run` (a run id, with the row's `repoPath`) or `url`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimelineLink {
    pub kind: String,
    pub target: String,
}

/// Live step progress of a running workflow run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunProgress {
    pub done: u32,
    pub total: u32,
    pub step: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimelineEvent {
    pub id: String,
    pub ts_ms: i64,
    pub category: String,
    pub kind: String,
    /// The bold lead of the row: the agent, `Workflow`, `Git`…
    pub title: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<TimelineLink>,
    /// Set on a running workflow run only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunProgress>,
    /// The workflow run this row belongs to, so the Workflows filter keeps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TimelineQuery {
    #[serde(default)]
    pub repo_path: Option<String>,
    /// One of [`CATEGORIES`]; absent shows every row.
    #[serde(default)]
    pub category: Option<String>,
    /// Case-insensitive text search over title, text and detail.
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    /// A cheap badge-only read, with no timeline rows.
    #[serde(default)]
    pub badge_only: bool,
}

impl TimelineQuery {
    fn limit(&self) -> usize {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    fn matches(&self, event: &TimelineEvent) -> bool {
        if let Some(category) = &self.category
            && event.category != *category
            && !(category == "workflows" && event.run_id.is_some())
        {
            return false;
        }
        if let Some(repo) = &self.repo_path
            && event.repo_path.as_deref() != Some(repo.as_str())
            && !(event.category == "system" && event.kind == "system-error")
        {
            return false;
        }
        match self
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
        {
            Some(needle) => {
                let needle = needle.to_lowercase();
                [Some(&event.title), Some(&event.text), event.detail.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|field| field.to_lowercase().contains(&needle))
            }
            None => true,
        }
    }
}

/// A row the caller records; the backend assigns the id and the time.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewEvent {
    pub category: String,
    pub kind: String,
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub link: Option<TimelineLink>,
    /// Derived from the event itself, never from the client or the clock, so
    /// every client that observes the event records one row. Absent: always inserts.
    #[serde(default)]
    pub dedup_key: Option<String>,
}

fn open(path: &Path) -> Result<Connection, String> {
    crate::db::open_with(path, &crate::db::TUIC_SCHEMA).map_err(|e| format!("timeline: {e}"))
}

pub(crate) fn record(path: &Path, event: &NewEvent, ts_ms: i64) -> Result<i64, String> {
    if !CATEGORIES.contains(&event.category.as_str()) {
        return Err(format!("timeline: unknown category {:?}", event.category));
    }
    if event.title.trim().is_empty() && event.text.trim().is_empty() {
        return Err("timeline: empty event".to_owned());
    }
    let conn = open(path)?;
    let (link_kind, link_ref) = match &event.link {
        Some(link) => (Some(link.kind.as_str()), Some(link.target.as_str())),
        None => (None, None),
    };
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO timeline_events
           (ts_ms, category, kind, title, text, detail, repo_path, link_kind, link_ref, dedup_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                ts_ms,
                event.category,
                event.kind,
                event.title,
                event.text,
                event.detail,
                event.repo_path,
                link_kind,
                link_ref,
                event.dedup_key
            ],
        )
        .map_err(|e| format!("record timeline event: {e}"))?;
    if inserted == 0
        && let Some(key) = &event.dedup_key
    {
        return conn
            .query_row(
                "SELECT id FROM timeline_events WHERE dedup_key = ?1",
                [key],
                |r| r.get(0),
            )
            .map_err(|e| format!("find recorded timeline event: {e}"));
    }
    Ok(conn.last_insert_rowid())
}

/// `%`, `_` and the escape character itself match literally in a `LIKE … ESCAPE '\'`.
fn like_pattern(needle: &str) -> String {
    let mut out = String::from("%");
    for c in needle.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Stored rows narrowed by `filter` in SQL before `limit`, so a category, repo
/// or search whose rows are older than the newest `limit` rows still finds them.
/// The Workflows filter keeps agent rows with a recorded worker binding.
fn stored(path: &Path, filter: &TimelineQuery, limit: usize) -> Result<Vec<TimelineEvent>, String> {
    let conn = open(path)?;
    let needle = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(like_pattern);
    let mut query = conn
        .prepare(
            "SELECT e.id, e.ts_ms, e.category, e.kind, e.title, e.text, e.detail,
                    COALESCE(w.project, e.repo_path), e.link_kind, e.link_ref, w.run_id
               FROM timeline_events e LEFT JOIN workflow_worker_runs w
                 ON e.category = 'agents' AND e.link_kind = 'terminal' AND e.link_ref = w.session_id
              WHERE (?1 IS NULL OR e.category = ?1 OR (?1 = 'workflows' AND w.run_id IS NOT NULL))
                AND (?2 IS NULL OR COALESCE(w.project, e.repo_path) = ?2
                     OR (e.category = 'system' AND e.kind = 'system-error'))
                AND (?3 IS NULL OR e.title LIKE ?3 ESCAPE '\\' OR text LIKE ?3 ESCAPE '\\'
                     OR detail LIKE ?3 ESCAPE '\\')
              ORDER BY e.ts_ms DESC, e.id DESC LIMIT ?4",
        )
        .map_err(|e| format!("read timeline: {e}"))?;
    let rows = query
        .query_map(
            params![filter.category, filter.repo_path, needle, limit as i64],
            |row| {
                let link_kind: Option<String> = row.get(8)?;
                let link_ref: Option<String> = row.get(9)?;
                Ok(TimelineEvent {
                    id: format!("evt:{}", row.get::<_, i64>(0)?),
                    ts_ms: row.get(1)?,
                    category: row.get(2)?,
                    kind: row.get(3)?,
                    title: row.get(4)?,
                    text: row.get(5)?,
                    detail: row.get(6)?,
                    repo_path: row.get(7)?,
                    link: link_kind
                        .zip(link_ref)
                        .map(|(kind, target)| TimelineLink { kind, target }),
                    run: None,
                    run_id: row.get(10)?,
                })
            },
        )
        .map_err(|e| format!("read timeline: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read timeline row: {e}"))
}

/// Merge the stored rows with the journal and run rows, filter, newest first.
pub(crate) fn list(path: &Path, query: &TimelineQuery) -> Result<Vec<TimelineEvent>, String> {
    let mut events = stored(path, query, MAX_LIMIT)?;
    let workers = crate::launch_service::transaction::workflow_worker_runs(&open(path)?)?;
    events.extend(sources::progress_rows(&workers)?);
    events.extend(sources::run_rows(query.repo_path.as_deref())?);
    events.retain(|event| query.matches(event));
    events.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms).then_with(|| b.id.cmp(&a.id)));
    events.truncate(query.limit());
    Ok(events)
}

/// Retention: delete rows older than `cutoff`. Closed terminals leave no
/// exception: a row never refers to a live terminal for its survival.
pub(crate) fn expire(path: &Path, cutoff_ms: i64) -> Result<usize, String> {
    let conn = open(path)?;
    conn.execute("DELETE FROM timeline_events WHERE ts_ms < ?1", [cutoff_ms])
        .map_err(|e| format!("expire timeline: {e}"))
}
