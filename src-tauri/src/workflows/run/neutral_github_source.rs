//! Durable GitHub source generations; polls and verified deliveries share this.
use super::{RunStore, runtime::WorkflowRuntime};
use crate::workflows::{
    github_trigger::{GithubResource, GithubSnapshot, snapshot_schema},
    trigger::TriggerEvent,
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
struct SourceState {
    snapshot: GithubSnapshot,
    epoch: u64,
    events: Vec<TriggerEvent>,
    #[serde(default)]
    unavailable: bool,
    /// RFC 3339 time of the first poll that no longer saw the resource; kept
    /// while it stays unavailable so retention counts from the first miss.
    #[serde(default)]
    unavailable_since: Option<String>,
    /// Projects whose admission of the current `events` completed. Outbox
    /// marker: an event is pending for a project until its name is here.
    #[serde(default)]
    admitted: BTreeSet<String>,
}
/// An unavailable source with nothing pending is deleted after this long.
const UNAVAILABLE_RETENTION: chrono::Duration = chrono::Duration::days(7);
impl RunStore {
    pub(super) fn known_github_numbers(
        &self,
        repository: &str,
        kind: GithubResource,
    ) -> Result<Vec<i64>, String> {
        let conn = self.trigger_connection()?;
        let mut query = conn
            .prepare("SELECT document FROM neutral_github_sources")
            .map_err(|e| e.to_string())?;
        query
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .map(|r| {
                serde_json::from_str::<SourceState>(&r.map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())
            })
            .filter_map(|r| match r {
                Ok(s)
                    if s.snapshot.open
                        && !s.unavailable
                        && s.snapshot.repository == repository
                        && s.snapshot.kind == kind =>
                {
                    Some(Ok(s.snapshot.number))
                }
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            })
            .collect()
    }

    pub(super) fn retire_github_source(
        &self,
        repository: &str,
        kind: GithubResource,
        number: i64,
    ) -> Result<(), String> {
        let resource = format!(
            "github:{}/{}/{number}",
            crate::workflows::github_trigger::repository(repository)?,
            match kind {
                GithubResource::Issue => "issue",
                GithubResource::PullRequest => "pull_request",
            }
        );
        let conn = self.trigger_connection()?;
        let document: Option<String> = conn
            .query_row(
                "SELECT document FROM neutral_github_sources WHERE resource=?1",
                [&resource],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(document) = document {
            let mut state: SourceState =
                serde_json::from_str(&document).map_err(|e| e.to_string())?;
            if state.unavailable {
                return Ok(());
            }
            state.unavailable = true;
            state.unavailable_since = Some(chrono::Utc::now().to_rfc3339());
            conn.execute(
                "UPDATE neutral_github_sources SET document=?2 WHERE resource=?1",
                params![
                    resource,
                    serde_json::to_string(&state).map_err(|e| e.to_string())?
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(super) fn retained_github_events(
        &self,
        repository: &str,
        kind: GithubResource,
        include_unavailable: bool,
    ) -> Result<Vec<TriggerEvent>, String> {
        let conn = self.trigger_connection()?;
        let mut query = conn
            .prepare("SELECT document FROM neutral_github_sources ORDER BY resource")
            .map_err(|e| e.to_string())?;
        let documents = query
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut events = Vec::new();
        for document in documents {
            let state: SourceState = serde_json::from_str(&document.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            if state.snapshot.repository == repository
                && state.snapshot.kind == kind
                && (include_unavailable || !state.unavailable)
            {
                events.extend(state.events);
            }
        }
        Ok(events)
    }

    /// The retained events of available sources that `project` has not admitted.
    pub(super) fn pending_github_events(
        &self,
        repository: &str,
        kind: GithubResource,
        project: &str,
    ) -> Result<Vec<TriggerEvent>, String> {
        Ok(self
            .github_states(repository, kind)?
            .into_iter()
            .filter(|s| !s.unavailable && !s.admitted.contains(project))
            .flat_map(|s| s.events)
            .collect())
    }

    /// Marks `events` admitted for `project`. A source that moved to a newer
    /// generation since is left pending: its new events are not these.
    pub(super) fn mark_github_admitted(
        &self,
        project: &str,
        events: &[TriggerEvent],
    ) -> Result<(), String> {
        let mut conn = self.trigger_connection()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        for event in events {
            let document: Option<String> = tx
                .query_row(
                    "SELECT document FROM neutral_github_sources WHERE resource=?1",
                    [&event.resource],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some(document) = document else { continue };
            let mut state: SourceState =
                serde_json::from_str(&document).map_err(|e| e.to_string())?;
            if state.epoch.to_string() != event.generation || !state.admitted.insert(project.into())
            {
                continue;
            }
            tx.execute(
                "UPDATE neutral_github_sources SET document=?2 WHERE resource=?1",
                params![
                    event.resource,
                    serde_json::to_string(&state).map_err(|e| e.to_string())?
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    fn github_states(
        &self,
        repository: &str,
        kind: GithubResource,
    ) -> Result<Vec<SourceState>, String> {
        let conn = self.trigger_connection()?;
        let mut query = conn
            .prepare("SELECT document FROM neutral_github_sources ORDER BY resource")
            .map_err(|e| e.to_string())?;
        let documents = query
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut states = Vec::new();
        for document in documents {
            let state: SourceState = serde_json::from_str(&document.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            if state.snapshot.repository == repository && state.snapshot.kind == kind {
                states.push(state);
            }
        }
        Ok(states)
    }

    /// Deletes sources unavailable for more than 7 days that no project in
    /// `projects` still has to admit and no run still references. An issue
    /// that reopens later is then seen as new.
    pub(super) fn prune_github_sources(
        &self,
        repository: &str,
        kind: GithubResource,
        projects: &[String],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, String> {
        let conn = self.trigger_connection()?;
        let mut deleted = 0;
        for state in self.github_states(repository, kind)? {
            let expired = state
                .unavailable_since
                .as_deref()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .is_some_and(|t| now - t.with_timezone(&chrono::Utc) > UNAVAILABLE_RETENTION);
            let pending =
                !state.events.is_empty() && projects.iter().any(|p| !state.admitted.contains(p));
            if !state.unavailable || !expired || pending {
                continue;
            }
            let resource = state.snapshot.resource()?;
            if self.resource_referenced(&conn, &resource)? {
                continue;
            }
            // Compare-and-delete: a poll that saw the resource again in the
            // meantime rewrote the document and keeps the row.
            deleted += conn
                .execute(
                    "DELETE FROM neutral_github_sources WHERE resource=?1 AND document=?2",
                    params![
                        resource,
                        serde_json::to_string(&state).map_err(|e| e.to_string())?
                    ],
                )
                .map_err(|e| e.to_string())?;
        }
        conn.execute("DELETE FROM neutral_trigger_self_heads WHERE resource NOT IN (SELECT resource FROM neutral_github_sources)", [])
            .map_err(|e| e.to_string())?;
        Ok(deleted)
    }

    /// Whether a trigger intent is waiting for, or a running run holds, `resource`.
    fn resource_referenced(
        &self,
        conn: &rusqlite::Connection,
        resource: &str,
    ) -> Result<bool, String> {
        let mut query = conn
            .prepare(
                "SELECT pending_receipt IS NOT NULL, active_run FROM neutral_trigger_resources
                WHERE resource=?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([resource], |r| {
                Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (pending, active) = row.map_err(|e| e.to_string())?;
            if pending {
                return Ok(true);
            }
            if let Some(run) = active
                && self.neutral_execution(&run)?.status
                    == super::neutral_execution::NeutralStatus::Running
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn normalize_github(
        &self,
        mut snapshot: GithubSnapshot,
        delivery_id: Option<String>,
    ) -> Result<Vec<TriggerEvent>, String> {
        snapshot.validate()?;
        snapshot.repository = snapshot.repository.to_ascii_lowercase();
        snapshot.labels = snapshot
            .labels
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let resource = snapshot.resource()?;
        let mut conn = self.trigger_connection()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let old: Option<String> = tx
            .query_row(
                "SELECT document FROM neutral_github_sources WHERE resource=?1",
                [&resource],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut old: Option<SourceState> = old
            .map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .transpose()?;
        let clock = |s: &GithubSnapshot| {
            chrono::DateTime::parse_from_rfc3339(&s.updated_at).map_err(|e| e.to_string())
        };
        if let Some(old) = &old
            && clock(&snapshot)? < clock(&old.snapshot)?
        {
            return Ok(Vec::new());
        }
        // Enrich only the same provider observation. A newer observation may
        // contain a retarget whose old ref is unknown, so invalidate it normally.
        let enriched = if let Some(old) = &mut old
            && snapshot.kind == GithubResource::PullRequest
            && old.snapshot.base_ref.is_none()
            && old.snapshot.updated_at == snapshot.updated_at
            && old.snapshot.open == snapshot.open
            && old.snapshot.head == snapshot.head
            && old.snapshot.base == snapshot.base
        {
            old.snapshot.base_ref = snapshot.base_ref.clone();
            true
        } else {
            false
        };
        let changed = old
            .as_ref()
            .is_none_or(|old| relevant(&old.snapshot) != relevant(&snapshot));
        // A run's own label write may be the only change: self events.
        let self_write = old
            .as_ref()
            .map(|old| (old.epoch, labels_only_added(&old.snapshot, &snapshot)));
        let previous = old.as_ref().map(|old| (old.epoch, old.snapshot.clone()));
        let state = if changed {
            let epoch = old.as_ref().map_or(Ok(1), |s| {
                s.epoch.checked_add(1).ok_or("GitHub generation exhausted")
            })?;
            let mut actions = Vec::new();
            if snapshot.open {
                if old.as_ref().is_none_or(|s| !s.snapshot.open) {
                    actions.push((if old.is_none() { "opened" } else { "reopened" }, None));
                } else if old.as_ref().is_some_and(|s| match snapshot.kind {
                    GithubResource::Issue => s.snapshot.material_digest != snapshot.material_digest,
                    GithubResource::PullRequest => {
                        s.snapshot.head != snapshot.head
                            || s.snapshot.base != snapshot.base
                            || s.snapshot.base_ref != snapshot.base_ref
                    }
                }) {
                    actions.push(("updated", None));
                }
                if snapshot.kind == GithubResource::Issue {
                    for label in &snapshot.labels {
                        if old
                            .as_ref()
                            .is_none_or(|s| !s.snapshot.labels.contains(label))
                        {
                            actions.push(("labeled", Some(label.clone())));
                        }
                    }
                }
            }
            let events = actions
                .into_iter()
                .map(|(action, label)| {
                    let action_kind = match action {
                        "opened" => super::super::github_trigger::GithubAction::Opened,
                        "reopened" => super::super::github_trigger::GithubAction::Reopened,
                        "labeled" => super::super::github_trigger::GithubAction::Labeled,
                        _ => super::super::github_trigger::GithubAction::Updated,
                    };
                    let mut values = snapshot.values(action_kind);
                    if let Some(label) = label {
                        values.insert("label".into(), serde_json::json!(label));
                    }
                    TriggerEvent {
                        source: crate::workflows::trigger::TriggerSource::Github,
                        kind: match snapshot.kind {
                            GithubResource::Issue => "issue",
                            GithubResource::PullRequest => "pull_request",
                        }
                        .into(),
                        resource: resource.clone(),
                        generation: epoch.to_string(),
                        event: action.into(),
                        delivery_id: delivery_id.clone(),
                        schema: snapshot_schema(snapshot.kind),
                        values,
                        actor: snapshot.actor.clone(),
                    }
                })
                .collect();
            SourceState {
                snapshot: snapshot.clone(),
                epoch,
                events,
                unavailable: false,
                unavailable_since: None,
                admitted: BTreeSet::new(),
            }
        } else {
            let mut old = old.ok_or("GitHub source state missing")?;
            // Re-observing the same state writes nothing.
            if !enriched && !old.unavailable && old.snapshot.updated_at == snapshot.updated_at {
                return Ok(Vec::new());
            }
            old.snapshot.updated_at = snapshot.updated_at.clone();
            old.unavailable = false;
            old.unavailable_since = None;
            old
        };
        if changed && let Some((epoch, previous)) = &previous {
            super::neutral_pr_self_events::record(
                &tx,
                previous,
                &snapshot,
                &epoch.to_string(),
                &state.epoch.to_string(),
            )?;
        }
        if changed && let Some((base, added)) = &self_write {
            super::neutral_trigger_store::record_self_events(
                &tx,
                &resource,
                &base.to_string(),
                &state.epoch.to_string(),
                added.as_ref(),
            )?;
        }
        tx.execute("INSERT INTO neutral_github_sources VALUES(?1,?2) ON CONFLICT(resource) DO UPDATE SET document=excluded.document",
            params![resource,serde_json::to_string(&state).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        // The source outbox retains the current events for crash-safe admission;
        // an unchanged observation itself emits no new source event.
        Ok(if changed { state.events } else { Vec::new() })
    }
}
/// The labels a new issue generation adds when nothing else relevant changed:
/// same lifecycle, same material and no label removed. Otherwise none.
fn labels_only_added(
    old: &GithubSnapshot,
    new: &GithubSnapshot,
) -> Option<std::collections::BTreeSet<String>> {
    let old_labels: std::collections::BTreeSet<_> = old.labels.iter().cloned().collect();
    let new_labels: std::collections::BTreeSet<_> = new.labels.iter().cloned().collect();
    (new.kind == GithubResource::Issue
        && old.open == new.open
        && old.material_digest == new.material_digest
        && old_labels.is_subset(&new_labels))
    .then(|| new_labels.difference(&old_labels).cloned().collect())
}
fn relevant(s: &GithubSnapshot) -> serde_json::Value {
    match s.kind {
        GithubResource::Issue => serde_json::json!([s.open, s.material_digest, s.labels]),
        GithubResource::PullRequest => serde_json::json!([s.open, s.head, s.base, s.base_ref]),
    }
}
impl WorkflowRuntime {
    pub(crate) fn known_github_numbers(
        &self,
        repository: &str,
        kind: GithubResource,
    ) -> Result<Vec<i64>, String> {
        self.neutral_owner()?
            .store
            .known_github_numbers(repository, kind)
    }

    pub(crate) fn prune_github_sources(
        &self,
        repository: &str,
        kind: GithubResource,
        projects: &[String],
    ) -> Result<usize, String> {
        self.neutral_owner()?.store.prune_github_sources(
            repository,
            kind,
            projects,
            chrono::Utc::now(),
        )
    }

    pub(crate) fn retire_github_source(
        &self,
        repository: &str,
        kind: GithubResource,
        number: i64,
    ) -> Result<(), String> {
        self.neutral_owner()?
            .store
            .retire_github_source(repository, kind, number)
    }
}
