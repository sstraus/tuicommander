//! Rows read where they already live: the progress journal and the workflow
//! run summaries. Nothing is copied, so retention stays with their owners.

use std::sync::Arc;

use super::{NewEvent, RunProgress, TimelineEvent, TimelineLink};
use crate::progress::{ProgressKind, ProgressRecentInput, ProgressStore};

const PROGRESS_ROWS: usize = 100;
const RUN_ROWS: usize = 100;
/// A done entry written this long before the run started still belongs to it.
const DONE_SLACK_MS: i64 = 30_000;

/// Blocked and delegated journal entries, one row each. `done` entries are not
/// rows of their own: the finished-run row carries their text.
pub(super) fn progress_rows() -> Result<Vec<TimelineEvent>, String> {
    let store = ProgressStore::open()?;
    let mut rows = Vec::new();
    for (kind, label) in [
        (ProgressKind::Blocked, "blocked"),
        (ProgressKind::Delegated, "delegated"),
    ] {
        let entries = store.recent(&ProgressRecentInput {
            kind: Some(kind),
            unread_only: None,
            limit: Some(PROGRESS_ROWS),
        })?;
        for recent in entries {
            let entry = recent.entry;
            let target = entry.target_name.as_deref();
            rows.push(TimelineEvent {
                id: format!("progress:{}", entry.id),
                ts_ms: i64::try_from(entry.created_at_ms).unwrap_or(i64::MAX),
                category: "agents".to_owned(),
                kind: format!("agent-{label}"),
                title: entry.agent_name.unwrap_or_else(|| "Agent".to_owned()),
                text: match (kind, target) {
                    (ProgressKind::Delegated, Some(name)) => {
                        format!("delegated → {name} · {}", entry.text)
                    }
                    _ => format!("{label} · {}", entry.text),
                },
                detail: entry.step.map(|step| format!("progress entry · {step}")),
                repo_path: Some(entry.project),
                link: entry.pty_id.map(|target| TimelineLink {
                    kind: "terminal".to_owned(),
                    target,
                }),
                run: None,
                run_id: None,
            });
        }
    }
    Ok(rows)
}

/// Time span of one run, so the agents' rows inside it can be tied to it.
pub(super) struct RunWindow {
    pub project: String,
    pub run_id: String,
    pub from_ms: i64,
    pub to_ms: i64,
}

pub(super) struct RunRows {
    pub rows: Vec<TimelineEvent>,
    pub windows: Vec<RunWindow>,
}

/// One row per run: running runs with live step progress, finished ones with
/// their outcome. `project` limits to one repository.
pub(super) fn run_rows(project: Option<&str>) -> Result<RunRows, String> {
    let summaries = crate::workflows::RunStore::open()?.recent_run_summaries(project, RUN_ROWS)?;
    let now = crate::db::retention::now_ms();
    let mut out = RunRows {
        rows: Vec::new(),
        windows: Vec::new(),
    };
    for value in summaries {
        let Some(id) = value["id"].as_str() else {
            continue;
        };
        let project = value["publication"]["project"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let status = value["status"]["type"].as_str().unwrap_or_default();
        let started = value["started_ms"].as_i64().unwrap_or(0);
        let updated = value["updated_ms"].as_i64().unwrap_or(started);
        let running = status == "running";
        out.windows.push(RunWindow {
            project: project.clone(),
            run_id: id.to_owned(),
            from_ms: started - DONE_SLACK_MS,
            to_ms: if running { now } else { updated },
        });
        let name = value["name"].as_str().unwrap_or("workflow");
        let total = u32::try_from(value["steps_total"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
        let done = u32::try_from(value["steps_done"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
        let step = value["current_node"].as_str().unwrap_or_default();
        let (kind, text) = match status {
            "running" => ("workflow-running", format!("{name} · running")),
            "completed" => ("workflow-completed", format!("{name} · completed")),
            "failed" => (
                "workflow-failed",
                format!("{name} · failed at step \"{step}\""),
            ),
            "cancelled" => ("workflow-stopped", format!("{name} · cancelled")),
            "expired" => ("workflow-stopped", format!("{name} · expired")),
            "limited" => ("workflow-stopped", format!("{name} · stopped at a limit")),
            _ => continue,
        };
        let steps = (total > 0).then(|| format!("{done}/{total} steps"));
        let minutes = (updated - started).max(0) / 60_000;
        let detail = [
            Some(format!("run {}", &id[..id.len().min(8)])),
            steps,
            (!running).then(|| format!("{minutes}m")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        out.rows.push(TimelineEvent {
            id: format!("run:{id}"),
            ts_ms: updated,
            category: "workflows".to_owned(),
            kind: kind.to_owned(),
            title: "Workflow".to_owned(),
            text,
            detail: Some(detail),
            repo_path: Some(project),
            link: Some(TimelineLink {
                kind: "workflow-run".to_owned(),
                target: id.to_owned(),
            }),
            run: running.then(|| RunProgress {
                done,
                total,
                step: step.to_owned(),
            }),
            run_id: Some(id.to_owned()),
        });
    }
    Ok(out)
}

/// Tie the agent rows written while a run of their project was active to it.
pub(super) fn tag_run_rows(events: &mut [TimelineEvent], windows: &[RunWindow]) {
    for event in events.iter_mut().filter(|e| e.category == "agents") {
        let Some(repo) = event.repo_path.as_deref() else {
            continue;
        };
        if let Some(window) = windows
            .iter()
            .find(|w| w.project == repo && (w.from_ms..=w.to_ms).contains(&event.ts_ms))
        {
            event.run_id = Some(window.run_id.clone());
        }
    }
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The latest journal text of `kind` this terminal wrote since `since_ms`.
fn latest_text(
    conn: &rusqlite::Connection,
    pty_id: &str,
    kind: &str,
    since_ms: i64,
) -> Option<String> {
    conn.query_row(
        "SELECT text FROM entries WHERE pty_id = ?1 AND kind = ?2 AND created_at_ms >= ?3
          ORDER BY id DESC LIMIT 1",
        rusqlite::params![pty_id, kind, since_ms],
        |row| row.get(0),
    )
    .ok()
}

/// Record that an agent finished a work cycle. Called from the completion
/// receipt, so it holds for terminals nobody was watching and for ones closed
/// later. The row shows the agent's own `done` text when it wrote one during
/// the cycle, else its announced intent.
pub(crate) fn record_agent_finished(
    state: &Arc<crate::state::AppState>,
    session_id: &str,
    duration_ms: u64,
) {
    let (agent_type, name) = crate::progress::session_identity(state, session_id);
    let project = crate::progress::project_for_session(state, session_id);
    let title = name
        .or_else(|| agent_type.as_deref().map(capitalised))
        .unwrap_or_else(|| "Terminal".to_owned());
    let session_id = session_id.to_owned();
    let work = move || {
        let now = crate::db::retention::now_ms();
        let since = now - i64::try_from(duration_ms).unwrap_or(i64::MAX) - DONE_SLACK_MS;
        let journal = ProgressStore::open().and_then(|store| store.connection());
        let (text, from_journal) = match &journal {
            Ok(conn) => match latest_text(conn, &session_id, "done", since)
                .or_else(|| latest_text(conn, &session_id, "intent", since))
            {
                Some(text) => (text, true),
                None => ("finished".to_owned(), false),
            },
            Err(_) => ("finished".to_owned(), false),
        };
        let event = NewEvent {
            category: "agents".to_owned(),
            kind: "agent-finished".to_owned(),
            title,
            text: if from_journal {
                format!("done · {text}")
            } else {
                text
            },
            detail: Some(format!("ran {}s", duration_ms / 1000)),
            repo_path: project,
            link: Some(TimelineLink {
                kind: "terminal".to_owned(),
                target: session_id,
            }),
            dedup_key: None,
        };
        if let Err(error) = super::record(&crate::db::path(crate::db::TUIC_DB), &event, now) {
            tracing::warn!(source = "timeline", %error, "Recording the finished run failed");
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            drop(handle.spawn_blocking(work));
        }
        Err(_) => work(),
    }
}

/// The history row of a PR transition the bell lists, or `None` for the
/// watcher-only `pushed` and `opened`. `url` is the PR page, when known.
pub(super) fn pr_event(
    transition: &crate::github_poller::PrTransition,
    url: Option<&str>,
) -> Option<NewEvent> {
    use crate::github_poller::PrTransition as T;
    let (repo_path, branch, pr_number, title) = match transition {
        T::Merged {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::Closed {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::Blocked {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::CiFailed {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::CiRecovered {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::ChangesRequested {
            repo_path,
            branch,
            pr_number,
            title,
        }
        | T::Ready {
            repo_path,
            branch,
            pr_number,
            title,
        } => (repo_path, branch, pr_number, title),
        T::Pushed { .. } | T::Opened { .. } => return None,
    };
    let kind = serde_json::to_value(transition).ok()?["type"]
        .as_str()?
        .replace('_', " ");
    Some(NewEvent {
        category: "git".to_owned(),
        kind: "pr".to_owned(),
        title: format!("PR #{pr_number}"),
        text: format!("{kind} · {title}"),
        detail: Some(branch.clone()),
        repo_path: Some(repo_path.clone()),
        link: url.map(|target| TimelineLink {
            kind: "url".to_owned(),
            target: target.to_owned(),
        }),
        dedup_key: None,
    })
}

/// Records a PR transition where the poller detects it, once for every client.
pub(crate) fn record_pr_transition(
    transition: &crate::github_poller::PrTransition,
    url: Option<&str>,
) {
    let Some(event) = pr_event(transition, url) else {
        return;
    };
    let work = move || {
        let now = crate::db::retention::now_ms();
        if let Err(error) = super::record(&crate::db::path(crate::db::TUIC_DB), &event, now) {
            tracing::warn!(source = "timeline", %error, "Recording the PR transition failed");
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            drop(handle.spawn_blocking(work));
        }
        Err(_) => work(),
    }
}
