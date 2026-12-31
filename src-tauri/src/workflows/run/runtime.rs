//! Daemon-owned neutral run ownership. Mailboxes wake actors; SQLite owns the work.
use super::RunStore;
use crate::state::AppState;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
#[cfg(test)]
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::Notify;

/// Standby retry of the owner lock: first wait, then doubling to the cap.
const OWNER_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(100);
const OWNER_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum ExecutorHealth {
    Owned,
    #[default]
    Standby,
    Failed {
        diagnostic: String,
    },
}

#[derive(Default)]
pub(crate) struct WorkflowRuntime {
    health: parking_lot::Mutex<ExecutorHealth>,
    pub(crate) factory_credentials: super::factory_credentials::FactoryCredentials,
    started: AtomicBool,
    pub(super) triggers_disabled: AtomicBool,
    state: parking_lot::Mutex<Weak<AppState>>,
    owner: parking_lot::Mutex<Option<Arc<RuntimeOwner>>>,
    pub(super) neutral_catalog:
        parking_lot::Mutex<Option<Arc<dyn crate::workflows::neutral_host::NeutralCatalogHost>>>,
}

pub(super) struct RuntimeOwner {
    // Never unlink this file: another process must lock the same inode.
    _lock: File,
    gitlab_poller: parking_lot::Mutex<Option<tokio::task::AbortHandle>>,
    pub(super) state: parking_lot::Mutex<Weak<AppState>>,
    pub(super) store: RunStore,
    actors: parking_lot::Mutex<HashMap<String, Arc<Notify>>>,
    pub(super) neutral_host:
        parking_lot::Mutex<Option<Arc<dyn super::neutral_runtime::NeutralHost>>>,
    pub(super) neutral_effect_calls: parking_lot::Mutex<std::collections::BTreeSet<String>>,
    pub(super) neutral_effect_tasks: parking_lot::Mutex<HashMap<String, tokio::task::AbortHandle>>,
    /// Effect digest -> whether this process's model invoke passed its launch gate.
    pub(super) model_launches: parking_lot::Mutex<HashMap<String, bool>>,
    #[cfg(test)]
    pub(super) neutral_effect_updates: Notify,
    #[cfg(test)]
    pub(super) neutral_effect_observers: parking_lot::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    neutral_result_updates: parking_lot::Mutex<HashMap<String, Weak<Notify>>>,
    pub(super) neutral_resource_releases: Notify,
    pub(super) neutral_mail_updates: Arc<Notify>,
    pub(super) neutral_trigger_lock: parking_lot::Mutex<()>,
    pub(super) neutral_start_lock: parking_lot::Mutex<()>,
}

impl RuntimeOwner {
    #[cfg(test)]
    pub(super) fn test_actor_mailbox(&self, run_id: &str) -> Arc<Notify> {
        let notify = Arc::new(Notify::new());
        self.actors.lock().insert(run_id.to_owned(), notify.clone());
        notify
    }

    pub(super) fn neutral_result_subscription(&self, run_id: &str) -> Arc<Notify> {
        let mut updates = self.neutral_result_updates.lock();
        updates.retain(|_, notify| notify.strong_count() > 0);
        if let Some(notify) = updates.get(run_id).and_then(Weak::upgrade) {
            return notify;
        }
        let notify = Arc::new(Notify::new());
        updates.insert(run_id.to_owned(), Arc::downgrade(&notify));
        notify
    }

    pub(super) fn wake_neutral_result_waiters(&self, run_id: &str) {
        if let Some(notify) = self
            .neutral_result_updates
            .lock()
            .get(run_id)
            .and_then(Weak::upgrade)
        {
            notify.notify_waiters();
        }
    }

    pub(super) fn wake_neutral_actor(&self, run_id: &str) {
        if let Some(notify) = self.actors.lock().get(run_id) {
            notify.notify_one();
        }
    }

    pub(super) fn wake_neutral_actors(&self) {
        for notify in self.actors.lock().values() {
            notify.notify_one();
        }
    }

    /// Tests take ownership directly; the daemon waits as a standby instead.
    #[cfg(test)]
    pub(super) fn acquire(path: &Path) -> Result<Arc<Self>, String> {
        Self::try_acquire(path)?.ok_or_else(|| {
            "workflow executor unavailable: another process owns the run database".into()
        })
    }

    #[cfg(test)]
    pub(super) async fn acquire_after_shutdown(path: &Path) -> Result<Arc<Self>, String> {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(owner) = Self::try_acquire(path)? {
                    return Ok(owner);
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| "previous workflow executor did not release the owner lock".to_owned())?
    }

    /// `Ok(None)` while another process holds the owner lock.
    fn try_acquire(path: &std::path::Path) -> Result<Option<Arc<Self>>, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create executor directory: {e}"))?;
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("owner.lock"))
            .map_err(|e| format!("open executor owner lock: {e}"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(format!("workflow executor unavailable: {e}"));
            }
        }
        // Ownership precedes even opening/recovering the store. Reads never recover.
        let store = RunStore::open_at(path)?;
        Ok(Some(Arc::new(Self {
            _lock: lock,
            gitlab_poller: Default::default(),
            state: Default::default(),
            store,
            actors: Default::default(),
            neutral_host: Default::default(),
            neutral_effect_calls: Default::default(),
            neutral_effect_tasks: Default::default(),
            model_launches: Default::default(),
            #[cfg(test)]
            neutral_effect_updates: Notify::new(),
            #[cfg(test)]
            neutral_effect_observers: Default::default(),
            neutral_result_updates: Default::default(),
            neutral_resource_releases: Notify::new(),
            neutral_mail_updates: Arc::new(Notify::new()),
            neutral_trigger_lock: Default::default(),
            neutral_start_lock: Default::default(),
        })))
    }

    fn start_gitlab_polling(&self, state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
        let task = super::native_host::gitlab_poll::spawn_gitlab_polling(state);
        *self.gitlab_poller.lock() = Some(task.abort_handle());
        task
    }

    fn stop_gitlab_polling(&self) {
        if let Some(task) = self.gitlab_poller.lock().take() {
            task.abort();
        }
    }
}

impl Drop for RuntimeOwner {
    fn drop(&mut self) {
        self.stop_gitlab_polling();
        for task in self.neutral_effect_tasks.get_mut().values() {
            task.abort();
        }
        self.neutral_mail_updates.notify_one();
        for notify in self.actors.get_mut().values() {
            notify.notify_one();
        }
    }
}

async fn acquire_ready_owner(
    weak: &Weak<AppState>,
    path: &std::path::Path,
) -> Option<(Arc<RuntimeOwner>, Vec<String>)> {
    let mut delay = OWNER_RETRY_FIRST;
    let mut first = true;
    loop {
        let path = path.to_owned();
        let result = tokio::task::spawn_blocking(move || {
            let Some(owner) = RuntimeOwner::try_acquire(&path)? else {
                return Ok(None);
            };
            let ids = owner.store.neutral_recovery_run_ids()?;
            Ok::<_, String>(Some((owner, ids)))
        })
        .await;
        let state = weak.upgrade()?;
        let health = match result {
            Ok(Ok(Some(ready))) => return Some(ready),
            Ok(Ok(None)) => ExecutorHealth::Standby,
            Ok(Err(diagnostic)) => ExecutorHealth::Failed { diagnostic },
            Err(error) => ExecutorHealth::Failed {
                diagnostic: error.to_string(),
            },
        };
        if first || *state.workflow_runtime.health.lock() != health {
            match &health {
                ExecutorHealth::Standby => tracing::info!(
                    source = "workflows",
                    "Workflow executor standby: another process owns the run database"
                ),
                ExecutorHealth::Failed { diagnostic } => {
                    tracing::warn!(source = "workflows", %diagnostic, "Workflow executor startup unavailable; retrying")
                }
                ExecutorHealth::Owned => unreachable!(),
            }
            *state.workflow_runtime.health.lock() = health;
        }
        first = false;
        drop(state);
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(OWNER_RETRY_MAX);
    }
}

impl WorkflowRuntime {
    pub(crate) fn health(&self) -> ExecutorHealth {
        self.health.lock().clone()
    }

    pub(crate) async fn factory_token(
        &self,
        run: &str,
        repository: &str,
    ) -> Result<Option<String>, String> {
        self.factory_credentials.token(run, repository).await
    }

    #[cfg(any(not(feature = "desktop"), test))]
    pub(crate) fn set_workflow_triggers(&self, enabled: bool) {
        self.triggers_disabled.store(!enabled, Ordering::Release);
    }

    /// Start once on both daemon boot paths, outside the WebView lifecycle.
    pub(crate) fn spawn(state: &Arc<AppState>) {
        if state.workflow_runtime.started.swap(true, Ordering::AcqRel) {
            return;
        }
        if state.workflow_runtime.neutral_catalog_host().is_err()
            && let Err(error) = super::native_host::NativeHost::install(state)
        {
            tracing::warn!(source = "workflows", %error, "Native operation catalog unavailable");
        }
        crate::story_adapter::binding::initialize_events(state);
        let weak = Arc::downgrade(state);
        *state.workflow_runtime.state.lock() = weak.clone();
        let path = crate::db::path(crate::db::WORKFLOW_RUNS_DB);
        tokio::spawn(async move {
            // A restarted daemon can start while the previous process still
            // releases the owner lock, and a second daemon may own it for as
            // long as it runs: wait as a standby instead of giving up (#2831-954e).
            let Some((owner, ids)) = acquire_ready_owner(&weak, &path).await else {
                return;
            };
            let Some(state) = weak.upgrade() else {
                return;
            };
            *owner.state.lock() = Arc::downgrade(&state);
            {
                let mut slot = state.workflow_runtime.owner.lock();
                *owner.neutral_host.lock() = state
                    .workflow_runtime
                    .neutral_catalog
                    .lock()
                    .clone()
                    .map(|host| host as Arc<dyn super::neutral_runtime::NeutralHost>);
                *slot = Some(owner.clone());
                *state.workflow_runtime.health.lock() = ExecutorHealth::Owned;
                drop(owner.start_gitlab_polling(&state));
            }
            // The profile lock also owns unattended worktree mutation and intake.
            // Start here, not at process boot: a standby starts nothing until it
            // acquires ownership, including after the previous owner exits.
            crate::worktree_policy::spawn_cleanup_scheduler(state.clone());
            super::neutral_mail::spawn(&owner);
            if let Err(error) = crate::workflows::github_poll::refresh(&state) {
                tracing::warn!(source="workflows",%error,"Neutral GitHub polling subscription refused");
            }
            let unreleased =
                super::delivery_checkout::unreleased(&owner.store).unwrap_or_else(|error| {
                    tracing::warn!(source="workflows",%error,"Delivery checkouts not listed");
                    Vec::new()
                });
            for id in ids.into_iter().chain(unreleased) {
                state.workflow_runtime.wake(&id);
            }
        });
    }

    pub(crate) fn shutdown_gitlab_polling(&self) {
        if let Some(owner) = self.owner.lock().as_ref() {
            owner.stop_gitlab_polling();
        }
    }

    /// Native services install one host for both transport authoring and execution.
    pub(crate) fn install_neutral_catalog_host(
        &self,
        host: Arc<dyn crate::workflows::neutral_host::NeutralCatalogHost>,
    ) {
        let owner = self.owner.lock();
        *self.neutral_catalog.lock() = Some(host.clone());
        if let Some(owner) = owner.as_ref() {
            *owner.neutral_host.lock() = Some(host);
            owner.wake_neutral_actors();
        }
    }

    pub(crate) fn neutral_catalog_host(
        &self,
    ) -> Result<Arc<dyn crate::workflows::neutral_host::NeutralCatalogHost>, String> {
        self.neutral_catalog
            .lock()
            .clone()
            .ok_or_else(|| "native catalog not installed".into())
    }

    #[cfg(test)]
    pub(super) fn attach_owner(&self, owner: Arc<RuntimeOwner>) {
        *self.owner.lock() = Some(owner);
        *self.health.lock() = ExecutorHealth::Owned;
    }

    /// Real delivery installation for transport tests, without the daemon schedulers.
    #[cfg(all(test, unix))]
    pub(crate) fn own_for_test(state: &Arc<AppState>) {
        super::native_host::NativeHost::install(state).unwrap();
        let path = crate::db::path(crate::db::WORKFLOW_RUNS_DB);
        let owner = RuntimeOwner::try_acquire(&path).unwrap().unwrap();
        state.workflow_runtime.attach_owner(owner);
    }

    pub(super) fn neutral_owner(&self) -> Result<Arc<RuntimeOwner>, String> {
        self.owner.lock().clone().ok_or_else(|| {
            "workflow executor unavailable: this daemon does not own the run database".into()
        })
    }

    /// Telegram callback access to the same owner used by daemon run commands.
    pub(crate) fn telegram_answer(
        &self,
        bot: &str,
        chat: i64,
        message: i64,
        token: &str,
    ) -> Result<bool, String> {
        self.neutral_owner()?
            .telegram_answer(bot, chat, message, token)
    }

    pub(crate) fn wake(&self, run_id: &str) {
        let Some(owner) = self.owner.lock().clone() else {
            return;
        };
        let mut actors = owner.actors.lock();
        if let Some(notify) = actors.get(run_id) {
            notify.notify_one();
            return;
        }
        let notify = Arc::new(Notify::new());
        actors.insert(run_id.to_owned(), notify.clone());
        tokio::spawn(run_actor(Arc::downgrade(&owner), run_id.to_owned(), notify));
    }
}

pub(super) async fn run_actor(owner: Weak<RuntimeOwner>, run_id: String, notify: Arc<Notify>) {
    super::neutral_runtime::actor(owner.clone(), &run_id, &notify).await;
    let Some(current) = owner.upgrade() else {
        return;
    };
    current.actors.lock().remove(&run_id);
    let state = current.state.lock().upgrade();
    let store = current.store.clone();
    drop(current);
    if let Some(state) = state {
        super::delivery_checkout::release(&state, &store, &run_id).await;
    }
}

#[cfg(test)]
#[path = "neutral_republish_tests.rs"]
mod neutral_republish_tests;

#[cfg(test)]
#[path = "neutral_transport_tests.rs"]
mod neutral_transport_tests;

#[cfg(test)]
#[path = "neutral_transport_fixture.rs"]
mod neutral_transport_fixture;

#[cfg(test)]
#[path = "neutral_trigger_transport_tests.rs"]
mod neutral_trigger_transport_tests;

#[cfg(test)]
#[path = "native_public_tests.rs"]
mod native_public_tests;

#[cfg(test)]
#[path = "native_public_checks_tests.rs"]
mod native_public_checks_tests;
#[cfg(test)]
#[path = "native_public_http_tests.rs"]
mod native_public_http_tests;
#[cfg(test)]
#[path = "native_public_support.rs"]
pub(super) mod native_public_support;

#[cfg(test)]
#[path = "native_agent_tests.rs"]
mod native_agent_tests;
#[cfg(test)]
#[path = "native_batch_tests.rs"]
mod native_batch_tests;
#[cfg(test)]
#[path = "native_stage_tests.rs"]
mod native_stage_tests;

#[cfg(test)]
#[path = "native_agent_tool_tests.rs"]
mod native_agent_tool_tests;

#[cfg(test)]
#[path = "parity_support.rs"]
mod parity_support;
#[cfg(test)]
#[path = "parity_tests.rs"]
mod parity_tests;

#[cfg(test)]
#[path = "correction_policy_tests.rs"]
mod correction_policy_tests;
#[cfg(test)]
#[path = "native_role_budget_tests.rs"]
mod native_role_budget_tests;

#[cfg(test)]
#[path = "parity_github_live.rs"]
mod parity_github_live;

#[cfg(test)]
#[path = "live_schedule_tests.rs"]
mod live_schedule_tests;
#[cfg(test)]
#[path = "scenario/mod.rs"]
mod scenario;

#[cfg(test)]
mod profile_owner_tests {
    use super::*;

    use crate::workflows::trigger::{NeutralTriggerBinding, TriggerSource};
    use serde_json::json;
    use std::time::Duration;

    async fn until(mut condition: impl FnMut() -> bool) {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    // Catches: a failed store open becoming a silent, permanent startup failure.
    #[tokio::test]
    async fn executor_startup_failure_is_visible_in_health_and_recovers_without_restart() {
        use tower::ServiceExt;
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = root.path().join("runs.sqlite3");
        std::fs::write(&path, "not a SQLite database").unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let weak = Arc::downgrade(&state);
        let retry = tokio::spawn(async move { acquire_ready_owner(&weak, &path).await.unwrap() });
        tokio::time::timeout(
            Duration::from_secs(10),
            until(|| {
                matches!(
                    state.workflow_runtime.health(),
                    ExecutorHealth::Failed { .. }
                )
            }),
        )
        .await
        .expect("store failure must be visible before clearing the fault");
        let router = crate::mcp_http::build_router(state.clone(), false, true);
        let health = |router: axum::Router| async move {
            let response = router
                .oneshot(
                    axum::http::Request::builder()
                        .uri("/health")
                        .header("host", "localhost")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 65_536)
                .await
                .unwrap();
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        };
        let failed = health(router.clone()).await;
        assert_eq!(failed["workflow_executor"]["state"], "failed");
        assert!(
            failed["workflow_executor"]["diagnostic"]
                .as_str()
                .unwrap()
                .contains("database")
        );
        std::fs::remove_file(root.path().join("runs.sqlite3")).unwrap();
        let (owner, ids) = tokio::time::timeout(Duration::from_secs(10), retry)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ids, Vec::<String>::new());
        state.workflow_runtime.attach_owner(owner);
        assert_eq!(health(router).await["workflow_executor"]["state"], "owned");
        assert_eq!(
            serde_json::to_value(ExecutorHealth::Standby).unwrap(),
            json!({"state":"standby"})
        );
    }

    // Catches: running the cleanup sweep or a GitLab request on a standby,
    // or never starting those jobs when the standby acquires the profile lock.
    #[tokio::test]
    async fn profile_services_are_owner_gated_across_standby_takeover() {
        let root = crate::test_support::SqliteTestDir::new(
            tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap(),
        );
        let _config = crate::config::set_config_dir_override(root.path().into());
        let lock_path = crate::db::path(crate::db::WORKFLOW_RUNS_DB);
        // Hold the real lock without starting an incumbent poller: an existing
        // process-local poller would mask a duplicate start in this fixture.
        let incumbent = RuntimeOwner::try_acquire(&lock_path).unwrap().unwrap();

        let (_fixture_state, install, requests, http) =
            super::super::neutral_gitlab_fixture::server(root.path(), json!([]), 200).await;
        // The generic GitLab protocol fixture does not load plugin settings;
        // native polling discovers accounts through the installed plugin schema.
        let manifest_path = root.path().join("plugins/gitlab/manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        manifest["settings"] = json!({
            "schema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {"project": {
                    "type": "string",
                    "title": "Default project path or ID",
                    "description": "Used when an account does not specify a project.",
                    "maxLength": 256,
                    "x-setting": {
                        "sensitivity": "public",
                        "apply": "service_restart",
                        "effect": "Reloads the provider with the saved default project.",
                        "operations": ["get", "set", "reset"],
                        "confirmationClass": "ordinary"
                    }
                }}
            },
            "defaults": {"project": ""}
        });
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(
            crate::plugin_settings::read_config("gitlab")
                .unwrap()
                .is_some()
        );
        let account = super::super::neutral_http::credential(&install.connector).unwrap();
        let host = install.base.trim_end_matches("/api/v4/");
        crate::plugins::write_plugin_data(
            "gitlab".into(),
            "work-items.json".into(),
            json!({"accounts": [{
                "id": account, "host": host, "project": "example/project",
                "resolvedProject": {"path": "example/project", "id": 1}
            }]})
            .to_string(),
        )
        .unwrap();
        let state = Arc::new(AppState::new(
            root.path().into(),
            root.path().join("worktrees"),
            Default::default(),
            Arc::new(parking_lot::Mutex::new(
                crate::app_logger::LogRingBuffer::new(32),
            )),
        ));
        crate::plugins::register_loaded_plugin_impl(
            &state,
            "gitlab".into(),
            vec!["net:http".into()],
        )
        .unwrap();

        let db = crate::db::open_with(
            &crate::db::path(crate::db::TUIC_DB),
            &crate::db::TUIC_SCHEMA,
        )
        .unwrap();
        db.execute(
            "INSERT INTO worktree_cleanup_keeps VALUES ('repo', 'expired', NULL, 0, 0)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO worktree_cleanup_keeps VALUES ('repo', 'kept', NULL, ?1, 1)",
            [i64::MAX],
        )
        .unwrap();
        // Seed an enabled binding; publication/enable validation is exercised
        // separately and no workflow starts on the first GitLab baseline poll.
        let draft = crate::workflows::trigger::TriggerBindingDraft {
            standing_grant: None,
            id: "profile-issue-intake".into(),
            publication: crate::workflows::neutral_publication::PublicationRef {
                project: root.path().to_str().unwrap().into(),
                id: "profile-workflow".into(),
                revision: 1,
            },
            source: TriggerSource::Gitlab,
            schedule: None,
            kind: "issue".into(),
            resource_prefix: format!("{}:issue/", install.connector.id),
            events: ["opened".into()].into(),
            filters: Default::default(),
            ignored_actors: Default::default(),
            mapping: crate::workflows::trigger::TriggerMapping {
                inputs: Default::default(),
                subject: Default::default(),
            },
            limits: super::super::neutral::NeutralLimits {
                max_activations: 1,
                max_concurrency: 1,
                max_duration_ms: 1000,
                effect_quotas: Default::default(),
            },
        };
        db.execute(
            "INSERT INTO neutral_trigger_bindings VALUES (?1, ?2, 1, ?3)",
            rusqlite::params![
                draft.publication.project,
                draft.id,
                serde_json::to_string(&NeutralTriggerBinding {
                    draft: draft.clone(),
                    revision: 1,
                    enabled: true,
                    refusal_reason: None,
                })
                .unwrap()
            ],
        )
        .unwrap();

        let log_path = root.path().join("workflow.log");
        let log = File::create(&log_path).unwrap();
        let _trace = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(move || log.try_clone().unwrap())
                .finish(),
        );
        struct StopGitLabPoller<'a>(&'a WorkflowRuntime);
        impl Drop for StopGitLabPoller<'_> {
            fn drop(&mut self) {
                self.0.shutdown_gitlab_polling();
            }
        }
        let _stop = StopGitLabPoller(&state.workflow_runtime);
        let runtime: Vec<_> = crate::BACKGROUND_SERVICES
            .iter()
            .filter(|service| service.name == "workflow_runtime")
            .collect();
        assert_eq!(runtime.len(), 1);
        assert_eq!(runtime[0].runs_on, crate::RunsOn::Both);
        (runtime[0].start)(&state);
        tokio::time::timeout(
            Duration::from_secs(10),
            until(|| {
                std::fs::read_to_string(&log_path)
                    .unwrap()
                    .contains("Workflow executor standby")
            }),
        )
        .await
        .expect("runtime did not observe the incumbent profile lock");

        let lease_count = || {
            db.query_row("SELECT count(*) FROM worktree_cleanup_keeps", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        let poll_count = || {
            requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(method, path, _)| method == "GET" && path == "/api/v4/projects/1/issues")
                .count()
        };
        // An incorrectly started job ticks immediately, not at the minute mark.
        assert!(
            tokio::time::timeout(
                Duration::from_millis(500),
                until(|| lease_count() != 2 || poll_count() != 0)
            )
            .await
            .is_err(),
            "standby ran cleanup or polled GitLab while the incumbent held the lock"
        );
        assert!(state.workflow_runtime.neutral_owner().is_err());

        drop(incumbent);
        tokio::time::timeout(
            Duration::from_secs(10),
            until(|| lease_count() == 1 && poll_count() == 1),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "promoted owner should leave one Keep and issue one GitLab poll (Keeps: {}, polls: {}):\n{}",
                lease_count(),
                poll_count(),
                std::fs::read_to_string(&log_path).unwrap(),
            )
        });
        let kept: String = db
            .query_row(
                "SELECT checkout_path FROM worktree_cleanup_keeps",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, "kept");
        assert!(state.workflow_runtime.neutral_owner().is_ok());
        http.abort();
    }

    // Catches: releasing the profile lock while the old intake task keeps polling.
    #[tokio::test]
    async fn dropping_runtime_owner_cancels_gitlab_intake() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let owner = RuntimeOwner::acquire(&root.path().join("workflow-runs.sqlite3")).unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let task = owner.start_gitlab_polling(&state);
        drop(owner);
        assert!(task.await.unwrap_err().is_cancelled());
    }

    // Catches: concurrent lock owners, or a stale lock blocking takeover.
    #[test]
    fn profile_lock_allows_one_owner_then_standby_takeover() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = root.path().join("workflow-runs.sqlite3");
        let first = RuntimeOwner::try_acquire(&path).unwrap().unwrap();
        assert!(RuntimeOwner::try_acquire(&path).unwrap().is_none());

        // The same acquisition loop admits a standby once the first lock drops.
        drop(first);
        let promoted = RuntimeOwner::try_acquire(&path).unwrap().unwrap();
        assert!(RuntimeOwner::try_acquire(&path).unwrap().is_none());
        drop(promoted);
    }
}
