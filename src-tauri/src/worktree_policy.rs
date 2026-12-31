//! Backend-owned Keep leases, unattended cleanup timing and post-merge steps.
use crate::{AppState, worktree};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
    time::Duration,
};
use tuic_ipc::paths::CanonicalPath as _;

type PolicyLock = parking_lot::Mutex<()>;
static POLICY_LOCKS: LazyLock<parking_lot::Mutex<HashMap<PathBuf, Weak<PolicyLock>>>> =
    LazyLock::new(Default::default);

/// Serialize Keep changes with same-process cleanup for this repository only.
/// Automatic archive also orders its final check across processes via the Git lock.
pub(crate) fn policy_lock(repo: &str) -> Arc<PolicyLock> {
    let key = crate::git::canonical_repo_root(Path::new(repo));
    let mut locks = POLICY_LOCKS.lock();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(PolicyLock::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Keep writers and safe-batch effects use the same profile lease across hosts.
/// Do not wait: an archive hook may itself call a Keep endpoint.
pub(crate) fn keep_effect_guard() -> Result<std::fs::File, String> {
    let path = crate::config::config_dir().join("worktree-keep-effect.lock");
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|error| error.to_string())?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| format!("Cannot open Keep effect lease {}: {error}", path.display()))?;
    file.try_lock()
        .map_err(|error| format!("Worktree Keep or archive already in progress: {error}"))?;
    Ok(file)
}

fn keep_keys(repo: &str, path: &str) -> (String, String) {
    let repo = tuic_git::git::canonical_repo_root(Path::new(repo));
    let checkout = Path::new(path)
        .canonicalize_verbatim()
        .unwrap_or_else(|_| path.into());
    (
        repo.to_string_lossy().into_owned(),
        checkout.to_string_lossy().into_owned(),
    )
}

pub(crate) const SCHEMA: &str = "CREATE TABLE worktree_cleanup_keeps (
    repo_path TEXT NOT NULL, checkout_path TEXT NOT NULL, fingerprint TEXT,
    expires_ms INTEGER NOT NULL, human_keep INTEGER NOT NULL, PRIMARY KEY (repo_path, checkout_path)
);";
const KEEP_MS: i64 = 24 * 60 * 60 * 1000;
const REINSPECT_MS: i64 = 10 * 60 * 1000;
/// An attempt starts about 100 git processes, so an unchanged refusal doubles
/// its wait up to this limit.
const MAX_REINSPECT_MS: i64 = 160 * 60 * 1000;

/// Why the archive clock leaves a merged checkout alone. It belongs to this
/// scheduler, not to the Keep table.
#[derive(Clone, PartialEq)]
struct ArchiveHold {
    tip: String,
    /// `None`: the checkout is not eligible, which its lifecycle already tells.
    detail: Option<String>,
    /// Monitoring count when the checkout was proven clean; the reason is shown
    /// only while the count stays the same.
    clean_status: Option<usize>,
    /// Waits for its creator session, not for a retry time.
    creator: bool,
    retry_at_ms: i64,
    wait_ms: i64,
}

impl ArchiveHold {
    fn new(checkout: &Path, tip: &str, detail: Option<String>, creator: bool) -> Self {
        let clean_status = detail.as_ref().and_then(|_| {
            let count = crate::monitoring_status::CACHE.read(checkout).1.ok()?;
            // Monitoring counts unchanged copied files; the removal proof does not.
            (count == 0 || !creator || tuic_git::worktree::dirty_files_at(checkout) == Ok(0))
                .then_some(count)
        });
        Self {
            tip: tip.to_owned(),
            detail,
            clean_status,
            creator,
            retry_at_ms: 0,
            wait_ms: REINSPECT_MS,
        }
    }
}

/// No expiry: a repeated refusal must be comparable with the previous one, so
/// that it neither announces a change nor retries at the same pace forever.
#[derive(Clone)]
pub(crate) struct ArchiveRefusals(moka::sync::Cache<(PathBuf, String), ArchiveHold>);

impl ArchiveRefusals {
    pub(crate) fn new() -> Self {
        Self(moka::sync::Cache::new(1024))
    }

    fn get(&self, repo: &str, id: &str) -> Option<ArchiveHold> {
        self.0.get(&(PathBuf::from(repo), id.to_owned()))
    }

    /// Returns whether a client sees something else now.
    fn remember(&self, repo: &str, id: &str, mut hold: ArchiveHold) -> bool {
        let previous = self.get(repo, id);
        if let Some(previous) = &previous
            && (&previous.tip, &previous.detail) == (&hold.tip, &hold.detail)
        {
            hold.wait_ms = (previous.wait_ms * 2).min(MAX_REINSPECT_MS);
        }
        hold.retry_at_ms = now_ms() + hold.wait_ms;
        let shown = |hold: &ArchiveHold| {
            let detail = hold.clean_status.and(hold.detail.clone())?;
            Some((hold.tip.clone(), detail))
        };
        let changed = previous.as_ref().and_then(shown) != shown(&hold);
        self.0.insert((PathBuf::from(repo), id.to_owned()), hold);
        changed
    }

    /// Returns whether a client saw the removed reason.
    fn forget(&self, repo: &str, id: &str) -> bool {
        self.0
            .remove(&(PathBuf::from(repo), id.to_owned()))
            .is_some_and(|hold| hold.detail.is_some())
    }

    /// Runs for each row at each sidebar refresh, so it starts no command: the
    /// tip is read in process and the status comes from the monitoring cache.
    pub(crate) fn for_checkout(&self, repo: &Path, id: &str, checkout: &Path) -> Option<String> {
        let hold = self.0.get(&(repo.to_path_buf(), id.to_owned()))?;
        let detail = hold.detail?;
        (tuic_git::worktree::checkout_tip(checkout).as_ref() == Ok(&hold.tip)
            && hold.clean_status.is_some()
            && crate::monitoring_status::CACHE.read(checkout).1.ok() == hold.clean_status)
            .then_some(detail)
    }

    pub(crate) fn project(
        &self,
        repo: &Path,
        id: &str,
        preview: &mut worktree::WorktreeRemovalPreview,
    ) {
        if preview.cleanup_decision.eligible
            && let Some(hold) = self.0.get(&(repo.to_path_buf(), id.to_owned()))
            && preview.lifecycle.tip.as_ref() == Some(&hold.tip)
            && let Some(detail) = hold.detail
        {
            preview.cleanup_decision = CleanupDecision {
                eligible: false,
                reason: "archive-refused",
                detail,
            };
        }
    }
}

fn announce_archive_refusals(state: &AppState, repo: &str) {
    use crate::{repo_watcher::RepoChangeKind, state::AppEvent};
    let repo_path = repo.to_owned();
    // Lifecycle readers subscribe to the general (not history-only) repo revision.
    state.invalidate_repo_caches_from_watch(repo);
    let _ = state.event_bus.send(AppEvent::RepoChanged {
        repo_path: repo_path.clone(),
        kind: RepoChangeKind::WorkingTree,
    });
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(
            "repo-changed",
            crate::repo_watcher::RepoChangedPayload {
                repo_path,
                kind: RepoChangeKind::WorkingTree,
            },
        );
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The only durable Keep owner. Expired and changed-checkout leases are removed
/// on access; the scheduler also expires records even when their repo is closed.
fn connection() -> Result<rusqlite::Connection, String> {
    crate::db::open_with(
        &crate::db::path(crate::db::TUIC_DB),
        &crate::db::TUIC_SCHEMA,
    )
    .map_err(|error| error.to_string())
}

#[cfg(test)]
pub(crate) fn keep(
    repo: &str,
    path: &str,
    fingerprint: Option<&str>,
    duration_ms: i64,
    human: bool,
) -> Result<(), String> {
    let policy = policy_lock(repo);
    let _guard = policy.lock();
    let _effect = keep_effect_guard()?;
    write_keep(repo, path, fingerprint, duration_ms, human)
}

fn write_keep(
    repo: &str,
    path: &str,
    fingerprint: Option<&str>,
    duration_ms: i64,
    human: bool,
) -> Result<(), String> {
    write_keeps(repo, [(path, fingerprint)], duration_ms, human)
}

fn write_keeps<'a>(
    repo: &str,
    leases: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    duration_ms: i64,
    human: bool,
) -> Result<(), String> {
    let mut conn = connection()?;
    let tx = conn.transaction().map_err(|error| error.to_string())?;
    let now = now_ms();
    tx.execute(
        "DELETE FROM worktree_cleanup_keeps WHERE expires_ms <= ?1",
        [now],
    )
    .map_err(|error| error.to_string())?;
    for (path, fingerprint) in leases {
        let (repo, path) = keep_keys(repo, path);
        tx.execute("INSERT INTO worktree_cleanup_keeps VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(repo_path, checkout_path) DO UPDATE SET fingerprint = ?3, expires_ms = CASE WHEN fingerprint IS ?3 THEN MAX(expires_ms, ?4) ELSE ?4 END, human_keep = CASE WHEN fingerprint IS ?3 THEN MAX(human_keep, ?5) ELSE ?5 END
            WHERE NOT (worktree_cleanup_keeps.human_keep AND NOT excluded.human_keep AND worktree_cleanup_keeps.fingerprint IS NOT excluded.fingerprint)",
            params![repo, path, fingerprint, now + duration_ms, human])
            .map_err(|error| error.to_string())?;
    }
    tx.commit().map_err(|error| error.to_string())
}

type KeepRow = (String, String, Option<String>, i64, bool);

// Read existing rows under their stored keys, including pre-normalization aliases.
// Such keys disappear on expiry, stale fingerprint, or explicit unkeep.
fn matching_keeps(
    conn: &rusqlite::Connection,
    repo: &str,
    path: &str,
) -> Result<Vec<KeepRow>, String> {
    let canonical = keep_keys(repo, path);
    let read = || -> rusqlite::Result<_> {
        let mut stmt = conn.prepare("SELECT repo_path, checkout_path, fingerprint, expires_ms, human_keep FROM worktree_cleanup_keeps WHERE expires_ms > ?1")?;
        let rows = stmt.query_map([now_ms()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()
    };
    let mut rows = read().map_err(|error| error.to_string())?;
    rows.retain(|(repo, checkout, ..)| keep_keys(repo, checkout) == canonical);
    Ok(rows)
}

fn active_keep(repo: &str, path: &str, human_only: bool) -> Result<bool, String> {
    let conn = connection()?;
    let rows = matching_keeps(&conn, repo, path)?;
    if rows.is_empty() {
        return Ok(false);
    }
    let current = rows
        .iter()
        .any(|(_, _, fingerprint, ..)| fingerprint.is_some())
        .then(|| {
            worktree::dirty_fingerprint_at(Path::new(path))
                .ok()
                .map(|value| value.0)
        })
        .flatten();
    let mut kept = false;
    for (repo, checkout, fingerprint, expires, human) in rows {
        if expires > now_ms()
            && (fingerprint.is_none() || current.is_none() || current == fingerprint)
        {
            kept |= !human_only || human;
        } else {
            conn.execute(
                "DELETE FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2 AND fingerprint IS ?3 AND expires_ms = ?4",
                params![repo, checkout, fingerprint, expires],
            ).map_err(|error| error.to_string())?;
        }
    }
    Ok(kept)
}

pub(crate) fn is_kept(repo: &str, path: &str) -> Result<bool, String> {
    active_keep(repo, path, false)
}

pub(crate) fn is_human_kept(repo: &str, path: &str) -> Result<bool, String> {
    active_keep(repo, path, true)
}

/// The automatic-delete transport calls this immediately before Git mutation.
pub(crate) fn guard_automatic_delete(repo: &str, workspace_id: &str) -> Result<(), String> {
    if let Ok(workspace) = worktree::resolve_any_workspace(Path::new(repo), workspace_id)
        && is_kept(repo, &workspace.path)?
    {
        return Err("Worktree kept by the shared cleanup policy".into());
    }
    Ok(())
}

pub(crate) struct KeepCheckout {
    path: String,
    identity: same_file::Handle,
}

impl KeepCheckout {
    pub(crate) fn new(path: String) -> Result<Self, String> {
        let identity = same_file::Handle::from_path(&path)
            .map_err(|error| format!("Cannot identify checkout for Keep: {error}"))?;
        Ok(Self { path, identity })
    }

    pub(crate) fn set(&self, repo: &str, workspace_id: &str, kept: bool) -> Result<(), String> {
        set_checkouts(repo, std::slice::from_ref(self), Some(workspace_id), kept)
            .map_err(String::from)
    }

    /// Caller holds policy and allocation across detach and this refresh.
    fn refresh_after_detach(&self, repo: &str) -> Result<(), KeepError> {
        self.validate_identity()?;
        let (fingerprint, _) = worktree::dirty_fingerprint_at(Path::new(&self.path))?;
        let (repo_key, path_key) = keep_keys(repo, &self.path);
        let saved = connection()?
            .query_row(
                "SELECT fingerprint FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2 AND human_keep",
                params![repo_key, path_key],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if saved.as_ref().and_then(|value| value.as_deref()) != Some(fingerprint.as_str()) {
            write_keep(repo, &self.path, Some(&fingerprint), KEEP_MS, true)?;
        }
        Ok(())
    }

    fn validate_identity(&self) -> Result<(), KeepError> {
        let current = same_file::Handle::from_path(&self.path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                KeepError::Stale
            } else {
                KeepError::Other(format!("Cannot verify checkout for Keep: {error}"))
            }
        })?;
        if current != self.identity {
            return Err(KeepError::Stale);
        }
        Ok(())
    }
}

pub(crate) enum KeepError {
    Stale,
    Other(String),
}

impl From<String> for KeepError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<KeepError> for String {
    fn from(error: KeepError) -> Self {
        match error {
            KeepError::Stale => "Checkout changed or moved; refresh before changing Keep".into(),
            KeepError::Other(message) => message,
        }
    }
}

pub(crate) fn keep_detached_checkouts(
    repo: &str,
    checkouts: &[KeepCheckout],
) -> Result<(), KeepError> {
    set_checkouts(repo, checkouts, None, true)
}

fn set_checkouts(
    repo: &str,
    checkouts: &[KeepCheckout],
    workspace_id: Option<&str>,
    kept: bool,
) -> Result<(), KeepError> {
    // Fingerprinting can spawn recursive Git processes. Only validation and
    // the lease transaction need to be ordered against an archive move.
    let fingerprints = kept.then(|| {
        checkouts
            .iter()
            .map(|checkout| {
                worktree::dirty_fingerprint_at(Path::new(&checkout.path))
                    .ok()
                    .map(|value| value.0)
            })
            .collect::<Vec<_>>()
    });
    let policy = policy_lock(repo);
    let _policy_guard = policy
        .try_lock()
        .ok_or_else(|| "Worktree operation in progress; retry Keep after it finishes".to_owned())?;
    let repo_path = Path::new(repo);
    let _effect = keep_effect_guard()?;
    let _allocation_guard = worktree::try_allocation_guard(repo_path)?;
    for checkout in checkouts {
        checkout.validate_identity()?;
    }
    match workspace_id {
        Some(id) => {
            if !worktree::resolve_any_workspace(repo_path, id)
                .is_ok_and(|workspace| workspace.path == checkouts[0].path)
            {
                return Err(KeepError::Stale);
            }
        }
        None => {
            let inventory = crate::git_reads::git_reads().worktree_inventory(repo_path, None)?;
            if checkouts.iter().any(|checkout| {
                !inventory
                    .detached_worktrees
                    .iter()
                    .any(|workspace| workspace.path == checkout.path)
            }) {
                return Err(KeepError::Stale);
            }
        }
    }
    if let Some(fingerprints) = fingerprints {
        write_keeps(
            repo,
            checkouts
                .iter()
                .zip(&fingerprints)
                .map(|(checkout, fingerprint)| (checkout.path.as_str(), fingerprint.as_deref())),
            KEEP_MS,
            true,
        )?;
    } else {
        let conn = connection()?;
        for (repo, checkout, ..) in matching_keeps(&conn, repo, &checkouts[0].path)? {
            conn.execute(
                "DELETE FROM worktree_cleanup_keeps WHERE repo_path = ?1 AND checkout_path = ?2",
                params![repo, checkout],
            )
            .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CleanupDecision {
    pub eligible: bool,
    pub reason: &'static str,
    pub detail: String,
}

/// One eligibility verdict for unattended cleanup and every client's display.
pub(crate) fn cleanup_decision(
    status: &worktree::WorkspaceLifecycleStatus,
    untracked: Option<usize>,
    live: &[worktree::WorktreeLiveSession],
) -> CleanupDecision {
    let (eligible, reason, detail) = if status.error.is_some()
        || status.commit_status == worktree::WorkspaceCommitStatus::Unknown
    {
        (
            false,
            "uncertain",
            status
                .error
                .clone()
                .unwrap_or_else(|| "completion proof is unknown".into()),
        )
    } else if status.commit_status != worktree::WorkspaceCommitStatus::Merged {
        (false, "unmerged", "work is not integrated".into())
    } else if status.removal_safety != worktree::WorkspaceRemovalSafety::Safe
        || status.dirty_files != Some(0)
        || untracked != Some(0)
        || status.missing_checkout
        || !live.is_empty()
        || !status.submodule_unpushed_commits.is_empty()
    {
        (false, "safety-blocked", "removal needs review".into())
    } else if status.tip.is_none() || status.base.is_none() || status.dirty_fingerprint.is_none() {
        (
            false,
            "uncertain",
            "completion proof cannot bind the checkout state".into(),
        )
    } else {
        (true, "merged", "merged and safe to archive".into())
    };
    CleanupDecision {
        eligible,
        reason,
        detail,
    }
}

/// Called by the backend clock, never by a client refresh.
pub(crate) fn archive_tick(state: &Arc<AppState>, repo: &str) -> Result<(), String> {
    let settings = crate::config::load_repo_settings();
    let local = crate::config::load_repo_local_config_from_path(Path::new(repo));
    let enabled = settings
        .repos
        .get(repo)
        .and_then(|entry| entry.auto_archive_merged)
        .or_else(|| local.and_then(|entry| entry.auto_archive_merged))
        .unwrap_or_else(|| crate::config::load_repo_defaults().auto_archive_merged);
    if !enabled {
        return Ok(());
    }
    let worktrees = worktree::get_worktree_paths(repo.to_owned())?;
    let branches: Vec<_> = worktrees.values().map(|w| w.branch.clone()).collect();
    let ref_keys = tuic_git::worktree::monitoring_ref_keys(Path::new(repo), &branches)?;
    let mut changed = false;
    // This clock runs every minute for every worktree. Until the full proof below,
    // a step may read files, refs and caches, but it starts no git in a checkout.
    for (id, workspace) in worktrees {
        if workspace.path == repo {
            continue;
        }
        let checkout = Path::new(&workspace.path);
        // Only a merged checkout can be eligible, and the sidebar's cached verdict
        // knows that; the removal preflight asks GitHub fresh for every unmerged branch.
        let verdict = tuic_git::worktree::inspect_workspace_monitoring_with_status(
            Path::new(repo),
            &workspace,
            ref_keys
                .get(&workspace.branch)
                .map(String::as_str)
                .ok_or("missing monitoring ref key"),
            Ok(0),
            |repo, branch, tip| {
                worktree::merged_github_pr_proves_tip_monitoring(state, repo, branch, tip)
            },
        );
        let Some(tip) = verdict
            .tip
            .filter(|_| verdict.commit_status == worktree::WorkspaceCommitStatus::Merged)
        else {
            continue;
        };
        // A lease of a changed checkout still counts here. The next sidebar
        // refresh, which compares fingerprints, or its expiry releases it.
        if !matching_keeps(&connection()?, repo, &workspace.path)?.is_empty() {
            continue;
        }
        if !worktree::live_sessions_in(state, checkout).is_empty() {
            changed |= state.archive_refusals.forget(repo, &id);
            continue;
        }
        let hold = state
            .archive_refusals
            .get(repo, &id)
            .filter(|hold| hold.tip == tip);
        let waits = |hold: &ArchiveHold| now_ms() < hold.retry_at_ms;
        if let Some(refusal) = worktree::live_creator_refusal(state, checkout) {
            if !hold.is_some_and(|hold| {
                hold.detail.as_ref() == Some(&refusal)
                    && (hold.clean_status.is_some() || waits(&hold))
            }) {
                let hold = ArchiveHold::new(checkout, &tip, Some(refusal), true);
                changed |= state.archive_refusals.remember(repo, &id, hold);
            }
            continue;
        }
        if hold.is_some_and(|hold| !hold.creator && waits(&hold)) {
            continue;
        }
        match archive_attempt(state, repo, &id, &workspace.path)? {
            Attempt::Done => changed |= state.archive_refusals.forget(repo, &id),
            Attempt::Refused(detail) => {
                let hold = ArchiveHold::new(checkout, &tip, detail, false);
                changed |= state.archive_refusals.remember(repo, &id, hold);
            }
        }
    }
    if changed {
        announce_archive_refusals(state, repo);
    }
    Ok(())
}

enum Attempt {
    /// Archived, or changed under the attempt: the next tick decides again.
    Done,
    /// `None`: not eligible, without an error to show.
    Refused(Option<String>),
}

/// At most two tries, each with a fresh proof and fingerprint.
fn archive_attempt(
    state: &Arc<AppState>,
    repo: &str,
    id: &str,
    checkout: &str,
) -> Result<Attempt, String> {
    let mut proven_tip = None;
    for attempt in 0..2 {
        let preview = worktree::inspect_worktree_removal(state, Path::new(repo), id);
        let status = &preview.lifecycle;
        if proven_tip
            .as_ref()
            .is_some_and(|tip| Some(tip) != status.tip.as_ref())
        {
            return Ok(Attempt::Done);
        }
        let (true, Some(fingerprint)) = (
            preview.cleanup_decision.eligible,
            status.dirty_fingerprint.as_deref(),
        ) else {
            return Ok(Attempt::Refused(None));
        };
        proven_tip = status.tip.clone();
        // A Keep from another client during inspection wins over this tick.
        if is_kept(repo, checkout)? {
            return Ok(Attempt::Done);
        }
        match worktree::finalize_merged_worktree_impl_with_confirmation(
            state,
            repo.to_owned(),
            id.to_owned(),
            worktree::ARCHIVE_AND_DROP_BRANCH.to_owned(),
            false,
            Some(fingerprint),
        ) {
            Ok(result) if result.action != "needs_confirmation" => return Ok(Attempt::Done),
            Ok(_) => {
                return Ok(Attempt::Refused(Some(
                    "Worktree needs confirmation before archiving".into(),
                )));
            }
            Err(error) if error == worktree::CHECKOUT_OCCUPIED => {
                return Ok(Attempt::Refused(None));
            }
            Err(error) if attempt == 1 => {
                tracing::warn!(repo, workspace = id, %error, "Automatic archive kept worktree");
                return Ok(Attempt::Refused(Some(error)));
            }
            Err(_) => {}
        }
    }
    Ok(Attempt::Done)
}

pub(crate) fn spawn_cleanup_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_secs(60));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            clock.tick().await;
            let state = state.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || {
                if let Ok(conn) = connection() {
                    let _ = conn.execute(
                        "DELETE FROM worktree_cleanup_keeps WHERE expires_ms <= ?1",
                        [now_ms()],
                    );
                }
                let repos: Vec<String> = state
                    .repo_watchers
                    .iter()
                    .map(|entry| entry.key().clone())
                    .collect();
                for repo in repos {
                    if let Err(error) = archive_tick(&state, &repo) {
                        tracing::warn!(repo, %error, "Worktree archive tick failed");
                    }
                    if let Err(error) = worktree::sweep_archive_retention_impl(&state, &repo) {
                        tracing::warn!(repo, %error, "Archive retention tick failed");
                    }
                }
            })
            .await
            {
                tracing::warn!(%error, "Worktree cleanup scheduler failed");
            }
        }
    });
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CleanupStep {
    Worktree,
    Switch,
    Pull,
    DeleteLocal,
    DeleteRemote,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupRequest {
    pub repo_path: String,
    pub workspace_id: String,
    pub branch_name: String,
    pub base_branch: String,
    pub steps: Vec<CleanupStep>,
    #[serde(default)]
    pub keep_worktree: bool,
    #[serde(default)]
    pub is_cross_repository: bool,
    pub worktree_action: Option<String>,
    #[serde(default)]
    pub worktree_dirty: bool,
    pub worktree_fingerprint: Option<String>,
    #[serde(default)]
    pub unstash: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StepReport {
    pub id: CleanupStep,
    pub error: Option<String>,
    pub note: Option<String>,
}

/// A typed, sequential command. Stop at the first failure; never report later
/// destructive steps as successful when a preceding step did not complete.
pub(crate) fn post_merge_cleanup_impl(
    state: &Arc<AppState>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    crate::git::validate_branch_name(&request.branch_name)?;
    crate::git::validate_branch_name(&request.base_branch)?;
    let repo = Path::new(&request.repo_path);
    let kept_checkout = if request.keep_worktree {
        worktree::resolve_any_workspace(repo, &request.workspace_id)
            .ok()
            .filter(|workspace| workspace.branch == request.branch_name)
            .map(|workspace| KeepCheckout::new(workspace.path))
            .transpose()?
    } else {
        None
    };
    if let Some(checkout) = &kept_checkout {
        checkout.set(&request.repo_path, &request.workspace_id, true)?;
    }
    let mut reports = Vec::new();
    let mut branch_warning = None;
    for step in &request.steps {
        if *step == CleanupStep::DeleteRemote && request.is_cross_repository {
            continue;
        }
        let mut note = None;
        let result = (|| -> Result<(), String> {
            match step {
                CleanupStep::Worktree => {
                    if let Some(action) = &request.worktree_action {
                        if !matches!(action.as_str(), "archive" | "delete") {
                            return Err("Invalid cleanup action".into());
                        }
                        if request.worktree_dirty && request.worktree_fingerprint.is_none() {
                            return Err("force requires expectedFingerprint from the confirmed lifecycle status".into());
                        }
                        let result = worktree::finalize_merged_worktree_impl_with_confirmation(
                            state,
                            request.repo_path.clone(),
                            request.workspace_id.clone(),
                            action.clone(),
                            request.worktree_dirty,
                            request.worktree_fingerprint.as_deref(),
                        )?;
                        if result.action == "needs_confirmation" {
                            return Err("Worktree state changed since confirmation; review it before cleanup".into());
                        }
                        branch_warning = result.branch_delete_warning;
                        note = branch_warning
                            .as_ref()
                            .map(|reason| format!("Branch kept: {reason}"));
                    }
                }
                CleanupStep::Switch => {
                    worktree::switch_branch_impl(
                        state,
                        request.repo_path.clone(),
                        request.base_branch.clone(),
                        false,
                        true,
                    )?;
                    if request.unstash {
                        crate::git_cli::git_cmd(repo).args(["stash", "pop"]).run()?;
                    }
                }
                CleanupStep::Pull => {
                    crate::git_cli::git_cmd(repo)
                        .timeout(crate::git_cli::FETCH_TIMEOUT)
                        .args(["pull", "--ff-only"])
                        .run()?;
                }
                CleanupStep::DeleteLocal => {
                    if branch_warning.is_some() {
                        return Err("Branch kept because worktree cleanup could not prove it safe to delete".into());
                    }
                    // Query the ref, not an English Git error message. A previous cleanup may already have removed it.
                    let probe = crate::git_cli::git_cmd(repo)
                        .args([
                            "show-ref",
                            "--verify",
                            "--quiet",
                            &format!("refs/heads/{}", request.branch_name),
                        ])
                        .run_raw()?;
                    let exists = match probe.status.code() {
                        Some(0) => true,
                        Some(1) => false,
                        _ => {
                            return Err(format!(
                                "Cannot inspect local branch: {}",
                                String::from_utf8_lossy(&probe.stderr)
                            ));
                        }
                    };
                    if exists {
                        if request.branch_name
                            == worktree::get_remote_default_branch(&request.repo_path)?
                        {
                            return Err("Refusing to delete the default branch".into());
                        }
                        if let Ok(workspace) =
                            worktree::resolve_any_workspace(repo, &request.workspace_id)
                        {
                            if workspace.branch != request.branch_name {
                                return Err("Workspace branch changed before cleanup".into());
                            }
                            worktree::guard_suspended_workspace(repo, &request.workspace_id)?;
                            for session in
                                worktree::live_sessions_in(state, Path::new(&workspace.path))
                            {
                                let _ =
                                    crate::pty::close_pty_core(state, &session.session_id, false);
                            }
                        }
                        // Keep the checkout protected from cleanup from detach (including
                        // Git hooks) until its lease reflects the resulting fingerprint.
                        let policy = kept_checkout
                            .as_ref()
                            .map(|_| policy_lock(&request.repo_path));
                        let _policy_guard = policy.as_ref().map(|policy| policy.lock());
                        let _effect = kept_checkout
                            .as_ref()
                            .map(|_| keep_effect_guard())
                            .transpose()?;
                        let _allocation_guard = kept_checkout
                            .as_ref()
                            .map(|checkout| -> Result<_, String> {
                                let guard = worktree::try_allocation_guard(repo)?;
                                checkout.validate_identity().map_err(String::from)?;
                                Ok(guard)
                            })
                            .transpose()?;
                        worktree::delete_local_branch_impl(
                            &request.repo_path,
                            &request.branch_name,
                            &request.workspace_id,
                            request.keep_worktree,
                        )?;
                        if request.keep_worktree {
                            note = Some(match &kept_checkout {
                                Some(checkout) => {
                                    match checkout.refresh_after_detach(&request.repo_path) {
                                        Ok(()) => "Worktree kept — HEAD is now detached".into(),
                                        Err(error) => format!(
                                            "Worktree left detached; could not refresh Keep: {}",
                                            String::from(error)
                                        ),
                                    }
                                }
                                None => "Worktree kept — HEAD is now detached".into(),
                            });
                        } else {
                            state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                                repo_path: request.repo_path.clone(),
                                workspace_id: request.workspace_id.clone(),
                                branch: request.branch_name.clone(),
                            });
                        }
                    }
                }
                CleanupStep::DeleteRemote => {
                    let remote = crate::git_cli::git_cmd(repo)
                        .timeout(crate::git_cli::FETCH_TIMEOUT)
                        .args([
                            "ls-remote",
                            "--heads",
                            "origin",
                            &format!("refs/heads/{}", request.branch_name),
                        ])
                        .run()?;
                    if !remote.stdout.trim().is_empty() {
                        crate::git_cli::git_cmd(repo)
                            .timeout(crate::git_cli::FETCH_TIMEOUT)
                            .args(["push", "origin", "--delete", &request.branch_name])
                            .run()?;
                    }
                }
            }
            Ok(())
        })();
        let failed = result.is_err();
        reports.push(StepReport {
            id: step.clone(),
            error: result.err(),
            note,
        });
        if failed {
            break;
        }
    }
    state.invalidate_repo_caches(&request.repo_path);
    Ok(reports)
}

pub(crate) async fn post_merge_cleanup_internal(
    state: Arc<AppState>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    tokio::task::spawn_blocking(move || post_merge_cleanup_impl(&state, request))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn post_merge_cleanup(
    state: tauri::State<'_, Arc<AppState>>,
    request: CleanupRequest,
) -> Result<Vec<StepReport>, String> {
    post_merge_cleanup_internal(state.inner().clone(), request).await
}

/// Read or change the shared lease. Clients hold only a render projection.
pub(crate) fn workspace_cleanup_keep_impl(
    state: &AppState,
    repo_path: &str,
    workspace_id: &str,
    kept: Option<bool>,
) -> Result<bool, String> {
    let workspace = worktree::resolve_any_workspace(Path::new(repo_path), workspace_id)?;
    if let Some(kept) = kept {
        KeepCheckout::new(workspace.path)?.set(repo_path, workspace_id, kept)?;
        state.invalidate_repo_caches(repo_path);
        let _ = state.event_bus.send(crate::state::AppEvent::RepoChanged {
            repo_path: repo_path.to_owned(),
            kind: crate::repo_watcher::RepoChangeKind::GitState,
        });
        #[cfg(feature = "desktop")]
        if let Some(handle) = state.app_handle.read().as_ref() {
            use tauri::Emitter;
            let _ = handle.emit(
                "repo-changed",
                serde_json::json!({"repo_path": repo_path, "kind": "git-state"}),
            );
        }
        return Ok(kept);
    }
    is_kept(repo_path, &workspace.path)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn workspace_cleanup_keep(
    state: tauri::State<'_, Arc<AppState>>,
    repo_path: String,
    workspace_id: String,
    kept: Option<bool>,
) -> Result<bool, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        workspace_cleanup_keep_impl(&state, &repo_path, &workspace_id, kept)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
#[path = "worktree_policy_tests.rs"]
mod tests;
