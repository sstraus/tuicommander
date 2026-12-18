//! Exact PR head claims share the trigger suppression ledger with label writes.
use super::{RunStore, neutral_trigger_store::TriggerIntent};
use crate::workflows::github_trigger::{GithubResource, GithubSnapshot};
use rusqlite::{Connection, params};

impl RunStore {
    pub(super) fn record_self_head(
        &self,
        receipt: &str,
        expected: &str,
        commit: &str,
        digest: &str,
    ) -> Result<(), String> {
        let intent: TriggerIntent = self
            .trigger_intent(receipt)?
            .ok_or("PR source intent missing")?;
        if intent.event.kind != "pull_request"
            || intent
                .event
                .values
                .get("head")
                .and_then(serde_json::Value::as_str)
                != Some(expected)
        {
            return Err("PR head claim differs from admitted source".into());
        }
        self.trigger_connection()?.execute(
            "INSERT INTO neutral_trigger_self_heads VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT DO NOTHING",
            params![intent.project, intent.admission.binding_id, intent.event.resource, intent.event.generation, commit, digest],
        ).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(super) fn record(
    conn: &Connection,
    old: &GithubSnapshot,
    new: &GithubSnapshot,
    base: &str,
    generation: &str,
) -> Result<(), String> {
    let resource = new.resource()?;
    // Head-only transitions qualify. A base, state or material change is foreign.
    if new.kind == GithubResource::PullRequest
        && old.open
        && new.open
        && old.head != new.head
        && old.base == new.base
        && old.base_ref.is_some()
        && old.base_ref == new.base_ref
        && old.material_digest == new.material_digest
        && old.labels == new.labels
    {
        conn.execute(
            "INSERT INTO neutral_trigger_self_events
             SELECT project,binding_id,resource,?3,effect_digest FROM neutral_trigger_self_heads
             WHERE resource=?1 AND base_generation=?2 AND head=?4 ON CONFLICT DO NOTHING",
            params![resource, base, generation, new.head],
        )
        .map_err(|e| e.to_string())?;
    }
    // Claims last for one source transition only, including failed writes.
    conn.execute(
        "DELETE FROM neutral_trigger_self_heads WHERE resource=?1 AND base_generation=?2",
        params![resource, base],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::run::{
        native_github_git::{Transfer, transfer_args},
        neutral_trigger_fixture::fixture,
    };
    use std::path::Path;

    fn git(path: &Path, args: &[&str]) -> String {
        let output = tuic_ipc::process::background_command("git")
            .current_dir(path)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", path.join("absent-global-gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().into()
    }

    // Catches overwrite of a foreign commit, create-vs-update lease confusion,
    // and a poll of our pushed head cancelling/restarting the originating run.
    #[test]
    fn pr_push_head_lease_and_self_event_do_not_overwrite_or_restart() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let root = dir.path();
        git(root, &["init", "--bare", "remote.git"]);
        git(root, &["init", "local"]);
        let local = root.join("local");
        git(&local, &["config", "user.name", "Workflow Test"]);
        git(
            &local,
            &["config", "user.email", "workflow@example.invalid"],
        );
        git(&local, &["commit", "--allow-empty", "-m", "initial"]);
        let first = git(&local, &["rev-parse", "HEAD"]);
        let remote = root.join("remote.git").to_string_lossy().into_owned();
        let push = |action| {
            tuic_ipc::process::background_command("git")
                .current_dir(&local)
                .args(transfer_args(&remote, action))
                .output()
                .unwrap()
        };
        assert!(
            push(Transfer::Create {
                branch: "feature",
                commit: &first
            })
            .status
            .success()
        );
        git(&local, &["commit", "--allow-empty", "-m", "fix"]);
        let second = git(&local, &["rev-parse", "HEAD"]);
        assert!(
            push(Transfer::Update {
                branch: "feature",
                commit: &second,
                expected: &first
            })
            .status
            .success()
        );
        assert!(
            !push(Transfer::Update {
                branch: "feature",
                commit: &first,
                expected: &first
            })
            .status
            .success()
        );
        assert!(
            !push(Transfer::Create {
                branch: "feature",
                commit: &first
            })
            .status
            .success()
        );
        assert_eq!(
            git(
                root,
                &["--git-dir", &remote, "rev-parse", "refs/heads/feature"]
            ),
            second
        );

        let f = fixture();
        let mut draft = f.draft.clone();
        draft.kind = "pull_request".into();
        f.enable(draft, 0);
        let mut raw: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/github-pr-rest.json")).unwrap();
        raw["head"]["sha"] = serde_json::json!(first);
        let batch = |raw: &serde_json::Value| {
            f.owner
                .admit_github_batch(
                    &f.workflows,
                    &f.catalog,
                    &f.handlers,
                    "/project",
                    "octo-org/example",
                    GithubResource::PullRequest,
                    vec![
                        crate::workflows::github_event::from_rest(
                            "octo-org/example",
                            GithubResource::PullRequest,
                            raw,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap()
        };
        let admitted = batch(&raw);
        let run = admitted[0].run_id.clone().unwrap();
        let intent = f
            .owner
            .store
            .trigger_original(
                "/project",
                "binding-a",
                "github:octo-org/example/pull_request/1347",
                "1",
            )
            .unwrap();
        f.owner
            .store
            .record_self_head(&intent.receipt, &first, &second, "effect")
            .unwrap();
        raw["head"]["sha"] = serde_json::json!(second);
        raw["updated_at"] = serde_json::json!("2026-11-11T10:00:01Z");
        assert!(batch(&raw).is_empty(), "own push started a second run");
        assert_eq!(
            f.owner.store.neutral_execution(&run).unwrap().status,
            crate::workflows::run::neutral_execution::NeutralStatus::Running,
            "own push cancelled its run"
        );
        // A later foreign head must still admit normally; a claim is not actor-wide.
        raw["head"]["sha"] = serde_json::json!("c".repeat(40));
        raw["updated_at"] = serde_json::json!("2026-11-11T10:00:02Z");
        assert_eq!(batch(&raw).len(), 1, "foreign push was suppressed");
    }
}

#[cfg(test)]
mod base_ref_tests {
    use super::*;
    use crate::workflows::run::neutral_trigger_fixture::fixture;

    fn remove_retained_destination(f: &crate::workflows::run::neutral_trigger_fixture::Fixture) {
        let conn = f.owner.store.trigger_connection().unwrap();
        let resource = "github:octo-org/example/pull_request/1347";
        let mut query = conn
            .prepare("SELECT receipt,document FROM neutral_trigger_intents WHERE resource=?1")
            .unwrap();
        let intents: Vec<(String, String)> = query
            .query_map([resource], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(intents.len(), 1);
        for (receipt, document) in intents {
            let mut intent: serde_json::Value = serde_json::from_str(&document).unwrap();
            // Legacy authority is absent from both source and retained intent.
            // Keeping main here would correctly deduplicate a new main poll.
            intent["event"]["values"]
                .as_object_mut()
                .unwrap()
                .remove("base_ref");
            intent["event"]["schema"]["fields"]
                .as_object_mut()
                .unwrap()
                .remove("base_ref");
            conn.execute(
                "UPDATE neutral_trigger_intents SET document=?2 WHERE receipt=?1",
                rusqlite::params![receipt, intent.to_string()],
            )
            .unwrap();
        }
        assert!(
            !f.owner
                .store
                .trigger_original("/project", "binding-a", resource, "1")
                .unwrap()
                .event
                .values
                .contains_key("base_ref")
        );
    }

    // Catches upgrading a historical ref-less row replaying unchanged PRs or
    // silently backfilling publication authority into retained source events.
    #[test]
    fn pr_base_ref_enrichment_does_not_readmit_old_source() {
        for missing in [true, false] {
            let f = fixture();
            let mut draft = f.draft.clone();
            draft.kind = "pull_request".into();
            f.enable(draft, 0);
            let mut raw: serde_json::Value =
                serde_json::from_str(include_str!("../fixtures/github-pr-rest.json")).unwrap();
            let batch = |raw: &serde_json::Value| {
                f.owner
                    .admit_github_batch(
                        &f.workflows,
                        &f.catalog,
                        &f.handlers,
                        "/project",
                        "octo-org/example",
                        GithubResource::PullRequest,
                        vec![
                            crate::workflows::github_event::from_rest(
                                "octo-org/example",
                                GithubResource::PullRequest,
                                raw,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap()
            };
            let first = batch(&raw);
            let run = first[0].run_id.clone().unwrap();
            let resource = "github:octo-org/example/pull_request/1347";
            let conn = f.owner.store.trigger_connection().unwrap();
            let document: String = conn
                .query_row(
                    "SELECT document FROM neutral_github_sources WHERE resource=?1",
                    [resource],
                    |row| row.get(0),
                )
                .unwrap();
            let mut old: serde_json::Value = serde_json::from_str(&document).unwrap();
            if missing {
                old["snapshot"].as_object_mut().unwrap().remove("base_ref");
            } else {
                old["snapshot"]["base_ref"] = serde_json::Value::Null;
            }
            for event in old["events"].as_array_mut().unwrap() {
                event["values"].as_object_mut().unwrap().remove("base_ref");
                event["schema"]["fields"]
                    .as_object_mut()
                    .unwrap()
                    .remove("base_ref");
            }
            remove_retained_destination(&f);
            conn.execute(
                "UPDATE neutral_github_sources SET document=?2 WHERE resource=?1",
                rusqlite::params![resource, old.to_string()],
            )
            .unwrap();
            assert!(
                batch(&raw).is_empty(),
                "upgrade re-admitted an unchanged PR; missing={missing}"
            );
            assert_eq!(
                f.owner.store.neutral_execution(&run).unwrap().status,
                crate::workflows::run::neutral_execution::NeutralStatus::Running
            );
            let document: String = conn
                .query_row(
                    "SELECT document FROM neutral_github_sources WHERE resource=?1",
                    [resource],
                    |row| row.get(0),
                )
                .unwrap();
            let enriched: serde_json::Value = serde_json::from_str(&document).unwrap();
            assert_eq!(enriched["epoch"], old["epoch"]);
            assert_eq!(enriched["snapshot"]["base_ref"], "main");
            assert_eq!(
                enriched["events"], old["events"],
                "old source authority was rewritten"
            );
            raw["updated_at"] = serde_json::json!("2026-11-11T10:00:01Z");
            assert!(
                batch(&raw).is_empty(),
                "a timestamp-only observation readmitted the enriched source"
            );
            raw["base"]["ref"] = serde_json::json!("release");
            raw["updated_at"] = serde_json::json!("2026-11-11T10:00:02Z");
            assert_eq!(
                batch(&raw).len(),
                1,
                "a real retarget after enrichment was ignored"
            );
            assert_ne!(
                f.owner.store.neutral_execution(&run).unwrap().status,
                crate::workflows::run::neutral_execution::NeutralStatus::Running
            );
        }
    }

    // Catches a retarget on the first post-upgrade poll being consumed as
    // metadata enrichment, leaving the old destination's run active.
    #[test]
    fn pr_first_upgrade_poll_invalidates_unknown_destination_after_provider_update() {
        for missing in [true, false] {
            for destination in ["main", "release"] {
                let f = fixture();
                let mut draft = f.draft.clone();
                draft.kind = "pull_request".into();
                f.enable(draft, 0);
                let mut raw: serde_json::Value =
                    serde_json::from_str(include_str!("../fixtures/github-pr-rest.json")).unwrap();
                let batch = |raw: &serde_json::Value| {
                    f.owner
                        .admit_github_batch(
                            &f.workflows,
                            &f.catalog,
                            &f.handlers,
                            "/project",
                            "octo-org/example",
                            GithubResource::PullRequest,
                            vec![
                                crate::workflows::github_event::from_rest(
                                    "octo-org/example",
                                    GithubResource::PullRequest,
                                    raw,
                                )
                                .unwrap(),
                            ],
                        )
                        .unwrap()
                };
                let first = batch(&raw);
                let run = first[0].run_id.clone().unwrap();
                let resource = "github:octo-org/example/pull_request/1347";
                let conn = f.owner.store.trigger_connection().unwrap();
                let document: String = conn
                    .query_row(
                        "SELECT document FROM neutral_github_sources WHERE resource=?1",
                        [resource],
                        |row| row.get(0),
                    )
                    .unwrap();
                let mut old: serde_json::Value = serde_json::from_str(&document).unwrap();
                if missing {
                    old["snapshot"].as_object_mut().unwrap().remove("base_ref");
                } else {
                    old["snapshot"]["base_ref"] = serde_json::Value::Null;
                }
                for event in old["events"].as_array_mut().unwrap() {
                    event["values"].as_object_mut().unwrap().remove("base_ref");
                    event["schema"]["fields"]
                        .as_object_mut()
                        .unwrap()
                        .remove("base_ref");
                }
                conn.execute(
                    "UPDATE neutral_github_sources SET document=?2 WHERE resource=?1",
                    rusqlite::params![resource, old.to_string()],
                )
                .unwrap();
                remove_retained_destination(&f);
                raw["base"]["ref"] = serde_json::json!(destination);
                raw["updated_at"] = serde_json::json!("2026-11-11T10:00:01Z");
                assert_eq!(
                    batch(&raw).len(),
                    1,
                    "newer provider observation was swallowed; missing={missing}, ref={destination}"
                );
                assert_ne!(
                    f.owner.store.neutral_execution(&run).unwrap().status,
                    crate::workflows::run::neutral_execution::NeutralStatus::Running,
                    "the unknown historical destination must not keep running"
                );
                assert!(batch(&raw).is_empty(), "the replacement must be idempotent");
            }
        }
    }

    // Catches both a same-SHA destination retarget being invisible to polling
    // and a retarget arriving with our pushed head being suppressed as ours.
    #[test]
    fn pr_same_sha_base_retarget_is_not_a_self_head_event() {
        for own_push in [false, true] {
            let f = fixture();
            let mut draft = f.draft.clone();
            draft.kind = "pull_request".into();
            f.enable(draft, 0);
            let mut raw: serde_json::Value =
                serde_json::from_str(include_str!("../fixtures/github-pr-rest.json")).unwrap();
            let batch = |raw: &serde_json::Value| {
                f.owner
                    .admit_github_batch(
                        &f.workflows,
                        &f.catalog,
                        &f.handlers,
                        "/project",
                        "octo-org/example",
                        GithubResource::PullRequest,
                        vec![
                            crate::workflows::github_event::from_rest(
                                "octo-org/example",
                                GithubResource::PullRequest,
                                raw,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap()
            };
            let admitted = batch(&raw);
            let run = admitted[0].run_id.clone().unwrap();
            let intent = f
                .owner
                .store
                .trigger_original(
                    "/project",
                    "binding-a",
                    "github:octo-org/example/pull_request/1347",
                    "1",
                )
                .unwrap();
            let original_sha = raw["base"]["sha"].clone();
            if own_push {
                f.owner
                    .store
                    .record_self_head(
                        &intent.receipt,
                        raw["head"]["sha"].as_str().unwrap(),
                        &"b".repeat(40),
                        "push",
                    )
                    .unwrap();
                raw["head"]["sha"] = serde_json::json!("b".repeat(40));
            }
            raw["base"]["ref"] = serde_json::json!("release");
            raw["updated_at"] = serde_json::json!("2026-11-11T10:00:01Z");
            assert_eq!(raw["base"]["sha"], original_sha);
            assert_eq!(
                batch(&raw).len(),
                1,
                "same-SHA retarget did not supersede; own_push={own_push}"
            );
            assert_ne!(
                f.owner.store.neutral_execution(&run).unwrap().status,
                crate::workflows::run::neutral_execution::NeutralStatus::Running,
                "retarget left the old destination run active; own_push={own_push}"
            );
        }
    }
}
