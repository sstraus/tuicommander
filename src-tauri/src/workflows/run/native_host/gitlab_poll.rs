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

/// Rows already logged as unconvertible, so a persistent bad row warns once per process.
static SKIPPED: LazyLock<parking_lot::Mutex<BTreeSet<(String, String, u64)>>> =
    LazyLock::new(Default::default);
type CursorKey = (String, String, String);

const PAGE_SIZE: usize = 100;
const PAGES_PER_TICK: usize = 10;

#[derive(Default)]
struct PollCursor {
    watermark: Option<String>,
    continuation: Option<KeysetContinuation>,
}

struct KeysetContinuation {
    token: String,
    newest: Option<String>,
}

// Use only the opaque token, never the provider-supplied destination or filters.
fn next_issue_token(link: Option<&str>) -> Result<Option<String>, String> {
    let Some(link) = link else { return Ok(None) };
    let target = link
        .strip_prefix('<')
        .ok_or("Invalid GitLab issue pagination link")?;
    let Some((target, relation)) = target.split_once('>') else {
        return Err("Invalid GitLab issue pagination link".into());
    };
    if relation.trim() != "; rel=\"next\"" {
        return Err("Unexpected GitLab issue pagination relation".into());
    }
    let url = url::Url::parse(target).map_err(|_| "Invalid GitLab issue pagination URL")?;
    url.query_pairs()
        .find(|(name, token)| name == "cursor" && !token.is_empty())
        .map(|(_, token)| Some(token.into_owned()))
        .ok_or_else(|| "GitLab issue pagination link has no keyset cursor".into())
}

fn offset_has_next(headers: &HashMap<String, String>, page: u64) -> bool {
    if let Some(next) = headers.get("x-next-page") {
        return !next.trim().is_empty();
    }
    // The gateway can retain only one Link field. No next link does not prove EOF.
    !headers.get("link").is_some_and(|link| {
        link.split('<').skip(1).any(|entry| {
            let Some((target, relation)) = entry.split_once('>') else {
                return false;
            };
            relation.trim().trim_end_matches(',').trim_end() == "; rel=\"last\""
                && url::Url::parse(target).is_ok_and(|url| {
                    url.query_pairs()
                        .any(|(name, value)| name == "page" && value.parse::<u64>() == Ok(page))
                })
        })
    })
}

fn finish_offset_cap(
    kind: &str,
    baseline: bool,
    first: Option<chrono::DateTime<chrono::FixedOffset>>,
    last: Option<chrono::DateTime<chrono::FixedOffset>>,
) -> Result<(), String> {
    if first.is_some() && first == last {
        // DEFERRED (2026-12-07) — REST offset endpoints have no supported
        // continuation across a capped tie. Saving an offset could skip unseen rows.
        return Err(format!(
            "GitLab {kind} polling reached the 1,000-row limit at one updated_at timestamp; \
             offset pagination cannot safely continue and some rows may not be seen"
        ));
    }
    if baseline {
        return Err("GitLab poll baseline exceeds the 1,000-row scan limit".into());
    }
    Ok(())
}

pub(in crate::workflows::run) fn spawn_gitlab_polling(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let weak = Arc::downgrade(state);
    tokio::spawn(async move {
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
    })
}

async fn poll(
    state: &Arc<AppState>,
    cursors: &mut BTreeMap<CursorKey, PollCursor>,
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
    cursors: &mut BTreeMap<CursorKey, PollCursor>,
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
                cursors.entry(key).or_default(),
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err("GitLab polling exceeded its 30-second project/kind budget".into())
        });
        if let Err(error) = result {
            report_error(state, Some(&project), &error);
        }
    }
}

async fn poll_kind(
    state: &Arc<AppState>,
    workflows: &WorkflowStore,
    project: &str,
    install: &GitLabInstall,
    kind: &str,
    cursor: &mut PollCursor,
) -> Result<(), String> {
    let endpoint = match kind {
        "issue" => "issues",
        "merge_request" => "merge_requests",
        "pipeline" => "pipelines",
        _ => return Err(format!("unsupported GitLab trigger kind: {kind}")),
    };
    let host = state.workflow_runtime.neutral_catalog_host()?;
    let catalog = host.catalog(project)?;
    let handlers = catalog.descriptors().map(|d| d.handler.clone()).collect();
    scan_pages(
        install,
        kind,
        endpoint,
        cursor,
        |url| {
            crate::plugin_http::plugin_http_fetch_declared_impl(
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
        },
        |baseline, event| {
            if baseline {
                state
                    .workflow_runtime
                    .neutral_owner()?
                    .retain_trigger_baseline(workflows, &catalog, &handlers, project, event)?;
            } else {
                state
                    .workflow_runtime
                    .admit_neutral_trigger(workflows, &catalog, &handlers, project, event)?;
            }
            Ok(())
        },
    )
    .await
}

async fn scan_pages<F: Future<Output = Result<crate::plugin_http::HttpResponse, String>>>(
    install: &GitLabInstall,
    kind: &str,
    endpoint: &str,
    cursor: &mut PollCursor,
    mut fetch: impl FnMut(url::Url) -> F,
    mut publish: impl FnMut(bool, crate::workflows::trigger::TriggerEvent) -> Result<(), String>,
) -> Result<(), String> {
    let baseline = cursor.watermark.is_none();
    let mut newest = cursor
        .continuation
        .as_ref()
        .map_or_else(|| cursor.watermark.clone(), |next| next.newest.clone());
    let mut first_updated = None;
    let mut last_updated = None;
    let mut page = 1;
    let mut requests = 0;
    let mut keyset = endpoint == "issues";
    // DEFERRED (2026-12-05) — the cursor lives in memory, so changes made while the app was
    // closed are not admitted after a restart: the first poll only records a baseline. The
    // trigger-binding store has no per-(project, connector, kind) cursor column to reuse.
    while requests < PAGES_PER_TICK {
        requests += 1;
        let mut url = url::Url::parse(&format!(
            "{}projects/{}/{endpoint}",
            install.base, install.project
        ))
        .map_err(|e| e.to_string())?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("per_page", &PAGE_SIZE.to_string())
                .append_pair("order_by", "updated_at")
                .append_pair("sort", if baseline { "desc" } else { "asc" });
            if endpoint != "pipelines" {
                query.append_pair("scope", "all");
            }
            if let Some(watermark) = &cursor.watermark {
                query.append_pair("updated_after", watermark);
            }
            if keyset {
                query.append_pair("pagination", "keyset");
                if let Some(next) = &cursor.continuation {
                    query.append_pair("cursor", &next.token);
                }
            } else {
                query.append_pair("page", &page.to_string());
            }
        }
        let response = fetch(url).await?;
        // Older issue endpoints either reject keyset or serve an offset page.
        // Never downgrade a scan with an active keyset checkpoint.
        if keyset && cursor.continuation.is_none() && matches!(response.status, 400 | 405) {
            keyset = false;
            // A rejected probe returned no page; keep the full offset scan budget.
            requests -= 1;
            continue;
        }
        if keyset && response.headers.contains_key("x-page") {
            if cursor.continuation.is_some() {
                return Err("GitLab returned offset pagination during an issue keyset scan".into());
            }
            keyset = false;
        }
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
        if rows.len() > PAGE_SIZE {
            return Err("GitLab poll page exceeds 100 rows".into());
        }
        for row in &rows {
            let updated = row.get("updated_at").and_then(Value::as_str);
            // Retain every first-page generation for deduplication and owner replay.
            // On later descending pages, stop once the overlap is covered.
            if baseline
                && (page > 1 || cursor.continuation.is_some())
                && precedes_cursor(updated, newest.as_deref())
            {
                cursor.watermark = newest;
                cursor.continuation = None;
                return Ok(());
            }
            if !keyset
                && let Some(timestamp) =
                    updated.and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            {
                first_updated.get_or_insert(timestamp);
                last_updated = Some(timestamp);
            }
            let next = updated
                .ok_or_else(|| "GitLab poll snapshot has no updated_at cursor".to_owned())
                .and_then(|updated| advance_cursor(newest.clone(), updated));
            let result = next.and_then(|next| {
                newest = next;
                event::poll_snapshot(install, kind, row).and_then(|event| event.trigger())
            });
            match result {
                Ok(event) => publish(baseline, event)?,
                Err(error) => {
                    let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
                    if SKIPPED
                        .lock()
                        .insert((install.connector.id.clone(), kind.to_owned(), id))
                    {
                        tracing::warn!(source = "workflows", %error, kind, id, "GitLab poll row skipped");
                    }
                }
            }
        }
        if keyset {
            if let Some(token) = next_issue_token(response.headers.get("link").map(String::as_str))?
            {
                if cursor
                    .continuation
                    .as_ref()
                    .is_some_and(|next| next.token == token)
                {
                    return Err("GitLab issue keyset cursor did not advance".into());
                }
                cursor.continuation = Some(KeysetContinuation {
                    token,
                    newest: newest.clone(),
                });
                continue;
            }
        } else if rows.len() == PAGE_SIZE && offset_has_next(&response.headers, page) {
            page += 1;
            continue;
        }
        cursor.watermark = newest.or_else(|| Some(chrono::Utc::now().to_rfc3339()));
        cursor.continuation = None;
        return Ok(());
    }
    if !keyset {
        finish_offset_cap(kind, baseline, first_updated, last_updated)?;
        cursor.watermark = newest;
    }
    Ok(())
}

fn precedes_cursor(updated: Option<&str>, cursor: Option<&str>) -> bool {
    let parse = |value: &str| chrono::DateTime::parse_from_rfc3339(value).ok();
    updated
        .and_then(parse)
        .zip(cursor.and_then(parse))
        .is_some_and(|(updated, cursor)| updated < cursor)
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
            question_id: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIE: &str = "2026-10-11T07:40:00Z";
    const BEFORE_TIE: &str = "2026-10-11T07:39:50Z";

    fn recorded_rows(kind: &str, first: u64, count: u64) -> String {
        let recorded: Value = serde_json::from_str(include_str!(
            "../../../../../plugins/gitlab/fixtures/recorded.json"
        ))
        .unwrap();
        let rows: Vec<_> = (first..first + count)
            .map(|id| {
                let mut row = recorded[kind].clone();
                row["id"] = id.into();
                row["iid"] = id.into();
                row["updated_at"] = TIE.into();
                row
            })
            .collect();
        serde_json::to_string(&rows).unwrap()
    }

    // Catches: admitting an unchanged baseline, dropping a good row after a bad
    // cursor timestamp, or accepting an issue binding scoped to merge requests.
    #[tokio::test]
    async fn issue_poll_retains_baseline_and_skips_a_bad_row_without_losing_the_next() {
        let f = crate::workflows::run::neutral_trigger_fixture::fixture();
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        let mut rows: Vec<Value> = serde_json::from_str(&recorded_rows("issue", 1, 1)).unwrap();
        let issue = rows.pop().unwrap();
        let event = event::poll_snapshot(&install, "issue", &issue)
            .unwrap()
            .trigger()
            .unwrap();
        let mut draft = f.draft.clone();
        draft.source = TriggerSource::Gitlab;
        draft.resource_prefix = format!("{}:mr:", install.connector.id);
        draft.events = [event.event.clone(), "closed".into()].into();
        draft.mapping.inputs = BTreeMap::from([("initial".into(), "issue".into())]);
        let error = f
            .workflows
            .preview_neutral_trigger_mapping("/project", &draft, &event, &f.catalog, &f.handlers)
            .unwrap_err();
        assert_eq!(error, "GitLab resource prefix does not match binding kind");
        let error = f
            .workflows
            .save_neutral_trigger_binding("/project", 0, draft.clone(), &f.catalog, &f.handlers)
            .unwrap_err();
        assert_eq!(error, "GitLab resource prefix does not match binding kind");
        draft.resource_prefix = event.resource;
        let saved = f
            .workflows
            .save_neutral_trigger_binding("/project", 0, draft, &f.catalog, &f.handlers)
            .unwrap();
        f.workflows
            .enable_neutral_trigger_binding(
                "/project",
                &saved.draft.id,
                saved.revision,
                true,
                &Default::default(),
                &f.catalog,
                &f.handlers,
            )
            .unwrap();

        let mut malformed = issue.clone();
        malformed["updated_at"] = "bad timestamp".into();
        let mut changed = issue.clone();
        changed["updated_at"] = "2026-10-11T07:40:05Z".into();
        changed["state"] = "closed".into();
        let mut cursor = PollCursor::default();
        for (page, expected_runs) in [
            (vec![issue.clone()], 0),
            (vec![issue], 0),
            (vec![malformed, changed], 1),
        ] {
            let mut runs = Vec::new();
            let mut published = 0;
            scan_pages(
                &install,
                "issue",
                "issues",
                &mut cursor,
                |_| {
                    std::future::ready(Ok(crate::plugin_http::HttpResponse {
                        status: 200,
                        headers: HashMap::new(),
                        body: serde_json::to_string(&page).unwrap(),
                    }))
                },
                |baseline, event| {
                    published += 1;
                    if baseline {
                        f.owner.retain_trigger_baseline(
                            &f.workflows,
                            &f.catalog,
                            &f.handlers,
                            "/project",
                            event,
                        )?;
                    } else {
                        let admissions = f.owner.admit_trigger(
                            &f.workflows,
                            &f.catalog,
                            &f.handlers,
                            "/project",
                            event,
                        )?;
                        runs.extend(
                            admissions
                                .into_iter()
                                .filter_map(|admission| admission.run_id),
                        );
                    }
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert!(cursor.watermark.is_some());
            assert_eq!(
                published, 1,
                "only one valid row should reach admission per tick"
            );
            assert_eq!(runs.len(), expected_runs);
            if let Some(run) = runs.first() {
                assert_eq!(
                    f.owner.store.neutral_run(run).unwrap().inputs["initial"],
                    serde_json::json!(1)
                );
            }
        }
    }

    // Catches: restarting a capped issue scan from its timestamp or losing the
    // final matching generation after a secondary-key continuation.
    #[tokio::test]
    async fn issue_keyset_continues_across_the_tick_cap() {
        let f = crate::workflows::run::neutral_trigger_fixture::fixture();
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        let last: Vec<Value> = serde_json::from_str(&recorded_rows("issue", 1001, 1)).unwrap();
        let event = event::poll_snapshot(&install, "issue", &last[0])
            .unwrap()
            .trigger()
            .unwrap();
        let mut draft = f.draft.clone();
        draft.source = TriggerSource::Gitlab;
        draft.resource_prefix = event.resource.clone();
        draft.events = [event.event.clone()].into();
        draft.mapping.inputs = BTreeMap::from([("initial".into(), "issue".into())]);
        let saved = f
            .workflows
            .save_neutral_trigger_binding("/project", 0, draft, &f.catalog, &f.handlers)
            .unwrap();
        let preview = f
            .workflows
            .preview_neutral_trigger_mapping(
                "/project",
                &saved.draft,
                &event,
                &f.catalog,
                &f.handlers,
            )
            .unwrap();
        f.workflows
            .enable_neutral_trigger_binding(
                "/project",
                &saved.draft.id,
                saved.revision,
                true,
                &preview.overlaps,
                &f.catalog,
                &f.handlers,
            )
            .unwrap();

        let mut cursor = PollCursor {
            watermark: Some(BEFORE_TIE.into()),
            ..Default::default()
        };
        let mut page = 0;
        let mut runs = Vec::new();
        for tick in 1..=2 {
            scan_pages(&install, "issue", "issues", &mut cursor, |url| {
                // Link shape recorded from GitLab.com project 278964. The
                // expanded REST snapshot rows and opaque tokens stress the cap.
                let expected_token = (page > 0).then(|| format!("tie-{page:02}"));
                let query: BTreeMap<_, _> = url.query_pairs().collect();
                assert_eq!(url.path(), "/api/v4/projects/1/issues");
                assert_eq!(query.get("pagination").map(|value| value.as_ref()), Some("keyset"));
                assert_eq!(query.get("updated_after").map(|value| value.as_ref()), Some(BEFORE_TIE));
                assert_eq!(query.get("cursor").map(|value| value.as_ref()), expected_token.as_deref());
                assert!(!query.contains_key("page"));
                let first = page * 100 + 1;
                page += 1;
                let mut headers = HashMap::new();
                if page <= 10 {
                    headers.insert("link".into(), format!(
                        "<https://gitlab.com/api/v4/projects/278964/issues?cursor=tie-{page:02}&id=278964&order_by=updated_at&page=1&pagination=keyset&per_page=100&scope=all&sort=asc&state=all&updated_after=2019-08-12T14%3A33%3A44%2B00%3A00&with_labels_details=false>; rel=\"next\""
                    ));
                }
                std::future::ready(Ok(crate::plugin_http::HttpResponse {
                    status: 200,
                    headers,
                    body: recorded_rows("issue", first, if page <= 10 { 100 } else { 1 }),
                }))
            }, |baseline, event| {
                assert!(!baseline);
                runs.extend(f.owner.admit_trigger(&f.workflows, &f.catalog, &f.handlers, "/project", event)?
                    .into_iter().filter_map(|admission| admission.run_id));
                Ok(())
            }).await.unwrap();
            assert_eq!(page, if tick == 1 { 10 } else { 11 });
            assert_eq!(runs.len(), if tick == 1 { 0 } else { 1 });
        }
        assert_eq!(
            f.owner.store.neutral_run(&runs[0]).unwrap().inputs["initial"],
            serde_json::json!(1001)
        );
    }

    // Catches: returning success after a full offset-only tie, or advancing the
    // watermark despite having no safe way to fetch unseen rows in the tie.
    #[tokio::test]
    async fn offset_tie_at_cap_reports_incomplete_without_advancing() {
        let state = crate::state::tests_support::make_test_app_state();
        let mut events = state.event_bus.subscribe();
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        let mut cursor = PollCursor {
            watermark: Some(BEFORE_TIE.into()),
            ..Default::default()
        };
        let mut count = 0;
        let error = scan_pages(
            &install,
            "merge_request",
            "merge_requests",
            &mut cursor,
            |url| {
                let page: u64 = url
                    .query_pairs()
                    .find(|(name, _)| name == "page")
                    .unwrap()
                    .1
                    .parse()
                    .unwrap();
                std::future::ready(Ok(crate::plugin_http::HttpResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: recorded_rows("mr", (page - 1) * 100 + 1, 100),
                }))
            },
            |_, _| {
                count += 1;
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert_eq!(count, 1_000);
        assert_eq!(cursor.watermark.as_deref(), Some(BEFORE_TIE));
        report_error(&state, Some("/project"), &error);
        let AppEvent::McpToast {
            message: Some(message),
            ..
        } = events.try_recv().unwrap()
        else {
            panic!("expected a poll warning")
        };
        assert!(message.contains("offset pagination cannot safely continue"));
    }

    // Catches: one refusal or one offset response disabling issue keyset for later ticks.
    #[tokio::test]
    async fn issue_keyset_fallback_lasts_only_one_tick() {
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        for probe_status in [400, 405, 200] {
            let mut cursor = PollCursor::default();
            let mut requests = Vec::new();
            for tick in 1..=2 {
                scan_pages(
                    &install,
                    "issue",
                    "issues",
                    &mut cursor,
                    |url| {
                        let keyset = url
                            .query_pairs()
                            .any(|(name, value)| name == "pagination" && value == "keyset");
                        requests.push((tick, keyset));
                        let status = if tick == 1 && keyset {
                            probe_status
                        } else {
                            200
                        };
                        let mut headers = HashMap::new();
                        if tick == 1 && status == 200 {
                            headers.insert("x-page".into(), "1".into());
                        }
                        std::future::ready(Ok(crate::plugin_http::HttpResponse {
                            status,
                            headers,
                            body: "[]".into(),
                        }))
                    },
                    |_, _| panic!("empty response should publish no event"),
                )
                .await
                .unwrap();
            }
            let expected = if probe_status == 200 {
                vec![(1, true), (2, true)]
            } else {
                vec![(1, true), (1, false), (2, true)]
            };
            assert_eq!(requests, expected, "probe status {probe_status}");
        }
    }

    // Catches: stopping at page one when only a later last link survives, or
    // alarming on a complete 1,000-row tie just because page ten is full.
    #[tokio::test]
    async fn offset_tie_at_cap_accepts_explicit_last_page() {
        let install = GitLabInstall::new(
            "https://gitlab.example.invalid/api/v4/".into(),
            1,
            "acct".into(),
        )
        .unwrap();
        // Header shapes recorded from GitLab.com project 278964. Exercise both
        // forms separately because a proxy may pass only one of the headers.
        for (name, value) in [
            ("x-next-page", ""),
            (
                "link",
                "<https://gitlab.com/api/v4/projects/278964/issues?page=1>; rel=\"first\", <https://gitlab.com/api/v4/projects/278964/issues?page=10>; rel=\"last\"",
            ),
        ] {
            let mut cursor = PollCursor::default();
            let mut retained = 0;
            scan_pages(&install, "merge_request", "merge_requests", &mut cursor, |url| {
                let page: u64 = url.query_pairs().find(|(name, _)| name == "page")
                    .unwrap().1.parse().unwrap();
                let headers = if page == 10 {
                    HashMap::from([(name.into(), value.into())])
                } else if page == 1 {
                    HashMap::from([("link".into(), "<https://gitlab.com/api/v4/projects/278964/issues?page=10>; rel=\"last\"".into())])
                } else {
                    HashMap::from([("link".into(), format!(
                        "<https://gitlab.com/api/v4/projects/278964/issues?page={}>; rel=\"next\", <https://gitlab.com/api/v4/projects/278964/issues?page=1>; rel=\"first\"", page + 1,
                    ))])
                };
                std::future::ready(Ok(crate::plugin_http::HttpResponse {
                    status: 200, headers, body: recorded_rows("mr", (page - 1) * 100 + 1, 100),
                }))
            }, |baseline, _| {
                assert!(baseline);
                retained += 1;
                Ok(())
            }).await.unwrap();
            assert_eq!(retained, 1_000, "{name}");
            assert_eq!(
                cursor.watermark.as_deref(),
                Some("2026-10-11T07:39:59+00:00")
            );
        }
    }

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
