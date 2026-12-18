use super::*;

impl RunStore {
    /// One current failure per definition, with last success from the same ledger.
    /// A later run supersedes it; reading does not retry or recover execution.
    pub(crate) fn attention_failures(&self) -> Result<Vec<(AutomationRun, Option<i64>)>, String> {
        let conn = self.connect()?;
        let mut query = conn.prepare(
            "WITH ranked AS (
                SELECT *,ROW_NUMBER() OVER (PARTITION BY automation_id ORDER BY created_ms DESC,id DESC) AS position
                FROM automation_runs
             ) SELECT snapshot_json,
                (SELECT MAX(finished_ms) FROM automation_runs success
                 WHERE success.automation_id=ranked.automation_id AND success.status='completed')
             FROM ranked WHERE position=1 AND status IN ('failed','timed_out','needs_you')
             AND json_extract(snapshot_json,'$.attention_dismissed_ms') IS NULL"
        ).map_err(error)?;
        query
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
            })
            .map_err(error)?
            .map(|row| {
                let (json, last_success) = row.map_err(error)?;
                Ok((decode(json)?, last_success))
            })
            .collect()
    }

    /// Hide one displayed failure from Needs You. The run, its definition and history stay.
    pub(crate) fn dismiss_attention(&self, run_id: &str, now_ms: i64) -> Result<(), String> {
        let changed = self
            .connect()?
            .execute(
                "UPDATE automation_runs
                 SET snapshot_json=json_set(snapshot_json,'$.attention_dismissed_ms',?2)
                 WHERE id=?1 AND status IN ('failed','timed_out','needs_you')",
                params![run_id, now_ms],
            )
            .map_err(error)?;
        if changed == 0 {
            return Err(format!(
                "Run {run_id} is not a failure that needs attention"
            ));
        }
        Ok(())
    }

    /// All failures completed in the elapsed 24-hour window, independent of history pages.
    pub fn activity_alerts(&self, now_ms: i64) -> Result<Vec<AutomationActivityAlert>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT id,json_extract(snapshot_json,'$.definition.name'),status,finished_ms
             FROM automation_runs WHERE status IN ('failed','timed_out')
             AND finished_ms>=?1 AND finished_ms<=?2 ORDER BY finished_ms DESC,id DESC",
            )
            .map_err(error)?;
        stmt.query_map(
            params![now_ms.saturating_sub(SummaryWindow::Day.millis()), now_ms],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .map_err(error)?
        .map(|row| {
            let (id, name, status, at_ms) = row.map_err(error)?;
            Ok(AutomationActivityAlert {
                id,
                name,
                at_ms,
                status: serde_json::from_value(serde_json::Value::String(status)).map_err(error)?,
            })
        })
        .collect()
    }

    /// Read newest-first pages, preserving history when definitions no longer exist.
    pub fn history(
        &self,
        automation_id: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<AutomationRun>, String> {
        if !(1..=100).contains(&limit) {
            return Err("automation history limit must be between 1 and 100".into());
        }
        let conn = self.connect()?;
        let (sql, values): (&str, Vec<rusqlite::types::Value>) = match automation_id {
            Some(id) => (
                "SELECT snapshot_json FROM automation_runs WHERE automation_id=?1 ORDER BY created_ms DESC,id DESC LIMIT ?2 OFFSET ?3",
                vec![id.to_owned().into(), limit.into(), offset.into()],
            ),
            None => (
                "SELECT snapshot_json FROM automation_runs ORDER BY created_ms DESC,id DESC LIMIT ?1 OFFSET ?2",
                vec![limit.into(), offset.into()],
            ),
        };
        let mut stmt = conn.prepare(sql).map_err(error)?;
        stmt.query_map(rusqlite::params_from_iter(values), |r| {
            r.get::<_, String>(0)
        })
        .map_err(error)?
        .map(|row| decode(row.map_err(error)?))
        .collect()
    }

    /// Collapse identical failures across the ledger before pagination. Non-failures
    /// remain individual rows; the representative is always the newest actual run.
    pub fn grouped_history(
        &self,
        automation_id: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<serde_json::Value>, String> {
        if !(1..=100).contains(&limit) {
            return Err("automation history limit must be between 1 and 100".into());
        }
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "WITH keyed AS (
                SELECT id, created_ms, snapshot_json,
                    CASE WHEN status='failed' THEN json_array(
                        'failed', automation_id,
                        json_extract(snapshot_json,'$.definition.repository'),
                        json_extract(snapshot_json,'$.definition.run_config'),
                        json_extract(snapshot_json,'$.reason'))
                    ELSE json_array('run',id) END AS failure_key
                FROM automation_runs WHERE (?1 IS NULL OR automation_id=?1)
            ), ranked AS (
                SELECT *, COUNT(*) OVER (PARTITION BY failure_key) AS failure_count,
                    ROW_NUMBER() OVER (PARTITION BY failure_key ORDER BY created_ms DESC,id DESC) AS position
                FROM keyed
            )
            SELECT snapshot_json,failure_count FROM ranked WHERE position=1
            ORDER BY created_ms DESC,id DESC LIMIT ?2 OFFSET ?3"
        ).map_err(error)?;
        stmt.query_map(params![automation_id, limit, offset], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(error)?
        .map(|row| {
            let (snapshot, count) = row.map_err(error)?;
            let mut value: serde_json::Value = serde_json::from_str(&snapshot).map_err(error)?;
            value["failure_count"] = count.into();
            Ok(value)
        })
        .collect()
    }

    /// Aggregate elapsed UTC windows [now-window, now], including open and skipped states.
    pub fn summary(&self, window: SummaryWindow, now_ms: i64) -> Result<RunSummary, String> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT status,COUNT(*) FROM automation_runs WHERE created_ms>=?1 AND created_ms<=?2 GROUP BY status").map_err(error)?;
        let mut summary = RunSummary::default();
        for row in stmt
            .query_map(
                params![now_ms.saturating_sub(window.millis()), now_ms],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .map_err(error)?
        {
            let (status, count) = row.map_err(error)?;
            let count = u64::try_from(count).map_err(error)?;
            let status =
                serde_json::from_value(serde_json::Value::String(status)).map_err(error)?;
            summary.total += count;
            summary.by_status.insert(status, count);
        }
        Ok(summary)
    }

    pub fn open_runs(&self) -> Result<Vec<AutomationRun>, String> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(&format!("SELECT snapshot_json FROM automation_runs WHERE status IN {OPEN} ORDER BY created_ms,id")).map_err(error)?;
        stmt.query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?
            .map(|row| decode(row.map_err(error)?))
            .collect()
    }

    /// Delete at most 256 final rows finished before the retention window. The
    /// database cleanup (`crate::db::retention`) repeats it until nothing is left.
    pub fn prune(&self, now_ms: i64, days: u32) -> Result<usize, String> {
        if days == 0 {
            return Err("automation retention must be positive".into());
        }
        let cutoff = now_ms.saturating_sub(i64::from(days) * SummaryWindow::Day.millis());
        self.connect()?
            .execute(
                &format!(
                    "DELETE FROM automation_runs WHERE id IN (SELECT id FROM automation_runs WHERE status NOT IN {OPEN} AND finished_ms<?1 ORDER BY finished_ms,id LIMIT 256)"
                ),
                [cutoff],
            )
            .map_err(error)
    }
}
