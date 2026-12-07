//! Desktop-safe, outbound-only intake over the already installed GitLab accounts.
use super::super::{
    native_config::{FamilyBinding, InstalledFamilies},
    neutral_http,
};
use crate::provider_gateway::plugin_egress::Declared;
use crate::state::{AppEvent, AppState};
use crate::workflows::{
    WorkflowStore,
    gitlab::{GitLabInstall, event},
    trigger::TriggerSource,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, LazyLock},
    time::Duration,
};

static POLLER: LazyLock<parking_lot::Mutex<Option<tokio::task::JoinHandle<()>>>> =
    LazyLock::new(Default::default);
/// Rows already logged as unconvertible, so a persistent bad row warns once per process.
static SKIPPED: LazyLock<parking_lot::Mutex<BTreeSet<(String, String, u64)>>> =
    LazyLock::new(Default::default);
type CursorKey = (String, String, String);

impl super::super::WorkflowRuntime {
    pub(crate) fn spawn_gitlab_polling(state: &Arc<AppState>) {
        let mut slot = POLLER.lock();
        if slot.is_some() {
            return;
        }
        let weak = Arc::downgrade(state);
        *slot = Some(tokio::spawn(async move {
            let mut cursors = BTreeMap::new();
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let Some(state) = weak.upgrade() else {
                    break;
                };
                if let Err(error) = poll(&state, &mut cursors).await {
                    report_error(&state, None, &error);
                }
            }
        }));
    }
    pub(crate) fn shutdown_gitlab_polling() {
        if let Some(task) = POLLER.lock().take() {
            task.abort();
        }
    }
}

async fn poll(
    state: &Arc<AppState>,
    cursors: &mut BTreeMap<CursorKey, String>,
) -> Result<(), String> {
    let workflows = WorkflowStore::open_at(&state.data_dir.join(crate::db::TUIC_DB))?;
    let bindings = workflows.all_neutral_trigger_bindings()?;
    if !bindings
        .iter()
        .any(|b| b.enabled && b.draft.source == TriggerSource::Gitlab)
    {
        return Ok(());
    }
    let installed = InstalledFamilies::load(state)?;
    let installs: BTreeMap<_, _> = installed
        .bindings
        .values()
        .filter_map(|binding| match binding {
            FamilyBinding::GitLab(install) => {
                Some((install.connector.id.clone(), install.as_ref().clone()))
            }
            _ => None,
        })
        .collect();
    let mut selected = BTreeSet::new();
    for binding in bindings {
        if binding.enabled && binding.draft.source == TriggerSource::Gitlab {
            for id in installs.keys() {
                if binding.draft.resource_prefix.starts_with(&format!("{id}:")) {
                    selected.insert((
                        binding.draft.publication.project.clone(),
                        id.clone(),
                        binding.draft.kind.clone(),
                    ));
                }
            }
        }
    }
    cursors.retain(|key, _| selected.contains(key));
    poll_selected(state, &workflows, &installs, selected, cursors).await;
    Ok(())
}

/// One failing project/kind is reported and never stops the remaining ones.
async fn poll_selected(
    state: &Arc<AppState>,
    workflows: &WorkflowStore,
    installs: &BTreeMap<String, GitLabInstall>,
    selected: BTreeSet<CursorKey>,
    cursors: &mut BTreeMap<CursorKey, String>,
) {
    for (project, id, kind) in selected {
        let key = (project.clone(), id.clone(), kind.clone());
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            poll_kind(
                state,
                workflows,
                &project,
                &installs[&id],
                &kind,
                cursors.get(&key).map(String::as_str),
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err("GitLab polling exceeded its 30-second project/kind budget".into())
        });
        match result {
            Ok(Some(cursor)) => {
                cursors.insert(key, cursor);
            }
            Ok(None) => {}
            Err(error) => report_error(state, Some(&project), &error),
        }
    }
}

async fn poll_kind(
    state: &Arc<AppState>,
    workflows: &WorkflowStore,
    project: &str,
    install: &GitLabInstall,
    kind: &str,
    cursor: Option<&str>,
) -> Result<Option<String>, String> {
    let endpoint = match kind {
        "issue" => "issues",
        "merge_request" => "merge_requests",
        "pipeline" => "pipelines",
        _ => return Err(format!("unsupported GitLab trigger kind: {kind}")),
    };
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let catalog = host.catalog(project)?;
    let handlers = catalog.descriptors().map(|d| d.handler.clone()).collect();
    let mut newest = cursor.map(str::to_owned);
    // DEFERRED (2026-12-05) — the cursor lives in memory, so changes made while the app was
    // closed are not admitted after a restart: the first poll only records a baseline. The
    // trigger-binding store has no per-(project, connector, kind) cursor column to reuse.
    for page in 1..=10 {
        let mut url = url::Url::parse(&format!(
            "{}projects/{}/{endpoint}",
            install.base, install.project
        ))
        .map_err(|e| e.to_string())?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("per_page", "100")
                .append_pair("page", &page.to_string())
                .append_pair("order_by", "updated_at")
                .append_pair("sort", if cursor.is_some() { "asc" } else { "desc" });
            if endpoint != "pipelines" {
                query.append_pair("scope", "all");
            }
            if let Some(cursor) = cursor {
                query.append_pair("updated_after", cursor);
            }
        }
        let response = crate::plugin_http::plugin_http_fetch_declared_impl(
            state,
            url.into(),
            Some("GET".into()),
            Some(HashMap::from([(
                "Accept".into(),
                "application/json".into(),
            )])),
            None,
            neutral_http::credential(&install.connector),
            "gitlab".into(),
            Declared::workflow(true, "gitlab.poll"),
        )
        .await?;
        if response.status != 200 {
            return Err(format!(
                "GitLab project {} {kind} polling returned HTTP {}",
                install.project, response.status
            ));
        }
        if response.body.len() > 10 * 1024 * 1024 {
            return Err("GitLab poll response exceeds 10 MiB".into());
        }
        let rows: Vec<Value> = serde_json::from_str(&response.body)
            .map_err(|e| format!("invalid GitLab poll response: {e}"))?;
        if rows.len() > 100 {
            return Err("GitLab poll page exceeds 100 rows".into());
        }
        let baseline = cursor.is_none();
        for row in &rows {
            let updated = row
                .get("updated_at")
                .and_then(Value::as_str)
                .ok_or("GitLab poll snapshot has no updated_at cursor")?;
            newest = advance_cursor(newest, updated)?;
            if !baseline {
                // A row that cannot convert must not block every later row: skip it, log it once.
                match event::poll_snapshot(install, kind, row).and_then(|e| e.trigger()) {
                    Ok(event) => {
                        state.workflow_runtime.admit_neutral_trigger(
                            workflows, &catalog, &handlers, project, event,
                        )?;
                    }
                    Err(error) => {
                        let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
                        if SKIPPED.lock().insert((
                            install.connector.id.clone(),
                            kind.to_owned(),
                            id,
                        )) {
                            tracing::warn!(source = "workflows", %error, kind, id, "GitLab poll row skipped");
                        }
                    }
                }
            }
        }
        if baseline {
            // First sight of this binding: history is not an event. Record the newest row only.
            return Ok(Some(
                newest.unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
            ));
        }
        if rows.len() < 100 {
            return Ok(newest);
        }
    }
    // Ascending scan: the cursor already sits after the last admitted page, so the next tick continues.
    Ok(newest)
}

/// Move the cursor to one second before `updated` when that is newer (the overlap is deduplicated by generation).
fn advance_cursor(current: Option<String>, updated: &str) -> Result<Option<String>, String> {
    let timestamp = chrono::DateTime::parse_from_rfc3339(updated)
        .map_err(|_| "GitLab poll snapshot has invalid updated_at")?;
    let candidate = timestamp - chrono::Duration::seconds(1);
    let newer = current.as_ref().is_none_or(|old| {
        chrono::DateTime::parse_from_rfc3339(old).is_ok_and(|old| old < candidate)
    });
    Ok(if newer {
        Some(candidate.to_rfc3339())
    } else {
        current
    })
}

fn report_error(state: &AppState, project: Option<&str>, error: &str) {
    let title = "GitLab workflow polling failed";
    let message = error.to_owned();
    tracing::warn!(source = "workflows", %message, "GitLab workflow polling failed");
    crate::state::notify_user(
        state,
        AppEvent::McpToast {
            title: title.into(),
            message: Some(message),
            level: "error".into(),
            sound: None,
            urgency: "normal".into(),
            origin_repo_path: project.map(str::to_owned),
            origin_session_id: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a credential or reachability error disappearing into backend logs
    // instead of reaching the existing browser/desktop notification channel.
    #[test]
    fn poll_failure_is_published_to_the_user_notification_channel() {
        let state = crate::state::tests_support::make_test_app_state();
        let mut events = state.event_bus.subscribe();
        report_error(
            &state,
            Some("/project"),
            "GitLab project 1 issue polling returned HTTP 401",
        );
        let AppEvent::McpToast {
            title,
            message,
            level,
            origin_repo_path,
            ..
        } = events.try_recv().unwrap()
        else {
            panic!("expected user notification");
        };
        assert_eq!(title, "GitLab workflow polling failed");
        assert_eq!(
            message.as_deref(),
            Some("GitLab project 1 issue polling returned HTTP 401")
        );
        assert_eq!(level, "error");
        assert_eq!(origin_repo_path.as_deref(), Some("/project"));
    }

    // Catches: one failing project/kind aborting the tick, so every later project stops polling.
    // The unsupported kind fails before any network call, deterministically.
    #[tokio::test]
    async fn a_failing_project_is_reported_and_the_others_still_poll() {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let mut events = state.event_bus.subscribe();
        let dir = tempfile::tempdir().unwrap();
        let workflows = WorkflowStore::open_at(&dir.path().join("definitions.sqlite3")).unwrap();
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        let id = install.connector.id.clone();
        let installs = BTreeMap::from([(id.clone(), install)]);
        let selected = ["/project-a", "/project-b", "/project-c"]
            .map(|project| (project.to_owned(), id.clone(), "unsupported".to_owned()))
            .into();
        poll_selected(
            &state,
            &workflows,
            &installs,
            selected,
            &mut BTreeMap::new(),
        )
        .await;
        let mut reported = Vec::new();
        while let Ok(AppEvent::McpToast {
            origin_repo_path, ..
        }) = events.try_recv()
        {
            reported.push(origin_repo_path.unwrap());
        }
        assert_eq!(reported, ["/project-a", "/project-b", "/project-c"]);
    }

    // Catches: a cursor that moves backwards or ignores the overlap, which would either
    // replay history or skip rows sharing the page boundary second.
    #[test]
    fn cursor_advances_monotonically_with_one_second_overlap() {
        let first = advance_cursor(None, "2026-01-01T00:00:10Z").unwrap();
        assert_eq!(first.as_deref(), Some("2026-01-01T00:00:09+00:00"));
        let same = advance_cursor(first.clone(), "2026-01-01T00:00:05Z").unwrap();
        assert_eq!(same, first);
        let later = advance_cursor(first, "2026-01-01T00:00:20Z").unwrap();
        assert_eq!(later.as_deref(), Some("2026-01-01T00:00:19+00:00"));
        assert!(advance_cursor(None, "garbage").is_err());
    }
}
