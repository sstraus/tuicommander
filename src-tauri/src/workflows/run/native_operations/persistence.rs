//! Host-only provenance, retained with its run in the shared run ledger.
use super::*;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Provenance {
    caller: NativeCaller,
    operator: bool,
    project: PathBuf,
    workspace: Option<CoarseWorkspace>,
    checks: Vec<CheckDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    factory_merge_grant: Option<crate::workflows::trigger::StandingGrant>,
}

impl NativeContext {
    fn provenance(&self) -> Provenance {
        Provenance {
            caller: self.caller.clone(),
            operator: self
                .ceiling
                .as_ref()
                .is_some_and(|c| c.contains(Capability::Operator)),
            project: self.project.clone(),
            workspace: self.workspace.clone(),
            checks: self.checks.clone(),
            factory_merge_grant: self.factory_merge_grant.clone(),
        }
    }

    /// Replaying a keyed start cannot add, replace or remove its original authority.
    pub(in crate::workflows::run) fn require_factory_merge_grant(
        store: &super::super::RunStore,
        run: &str,
        grant: Option<&crate::workflows::trigger::StandingGrant>,
    ) -> Result<(), String> {
        let document: Option<String> = store
            .connect()?
            .query_row(
                "SELECT provenance FROM neutral_native_bindings WHERE run_id=?1",
                [run],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let original = document
            .map(|s| serde_json::from_str::<Provenance>(&s))
            .transpose()
            .map_err(|e| e.to_string())?;
        if original
            .as_ref()
            .and_then(|p| p.factory_merge_grant.as_ref())
            != grant
        {
            return Err(
                "factory start already has a different merge grant; use a new start key".into(),
            );
        }
        Ok(())
    }

    pub(in crate::workflows::run) fn persist_binding(
        &self,
        store: &super::super::RunStore,
        run: &str,
    ) -> Result<(), String> {
        let conn = store.connect()?;
        let document = serde_json::to_string(&self.provenance()).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO neutral_native_bindings(run_id,provenance) VALUES(?1,?2)",
            params![run, document],
        )
        .map_err(|e| e.to_string())?;
        let original: String = conn
            .query_row(
                "SELECT provenance FROM neutral_native_bindings WHERE run_id=?1",
                [run],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let original: Provenance = serde_json::from_str(&original).map_err(|e| e.to_string())?;
        if original != self.provenance() {
            return Err("native run already has a different persisted trusted binding".into());
        }
        Ok(())
    }

    pub(in crate::workflows::run) fn restore_binding(
        state: &Arc<AppState>,
        store: &super::super::RunStore,
        run: &str,
    ) -> Result<Option<Self>, String> {
        let document: Option<String> = store
            .connect()?
            .query_row(
                "SELECT provenance FROM neutral_native_bindings WHERE run_id=?1",
                [run],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(document) = document else {
            return Ok(None);
        };
        let p: Provenance = serde_json::from_str(&document).map_err(|e| e.to_string())?;
        let ceiling = match &p.caller {
            NativeCaller::Owner => None,
            NativeCaller::Agent(_) => Some(CapabilitySet::from_spawn_arg(&serde_json::json!(
                if p.operator {
                    vec!["operator"]
                } else {
                    Vec::<&str>::new()
                }
            ))?),
        };
        let caller_id = match &p.caller {
            NativeCaller::Owner => "owner".into(),
            NativeCaller::Agent(key) => format!("agent:{key}"),
        };
        let context = Self {
            state: Arc::downgrade(state),
            caller: p.caller,
            caller_id,
            ceiling,
            project: p.project,
            workspace: p.workspace,
            checks: p.checks,
            factory_merge_grant: p.factory_merge_grant,
            bound: None,
            created_story_ids: None,
        };
        context.current(None)?;
        Ok(Some(context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // N2 run-ledger contract: restart preserves the exact grant (or its absence),
    // and replay cannot replace the authority retained by the original start.
    #[test]
    fn factory_merge_grant_round_trip_and_replay_are_exact() {
        let grant = crate::workflows::trigger::StandingGrant {
            repository: "owner/repo".into(),
            actions: ["pr.merge_pr".into()].into(),
        };
        for original in [None, Some(grant.clone())] {
            let mut f = crate::workflows::run::native_test_support::Fixture::new();
            f.context = NativeContext::capture(
                &f.state,
                NativeCaller::Owner,
                &f.context.project,
                vec!["exact-tree".into()],
            )
            .unwrap();
            f.context.factory_merge_grant = original.clone();
            let run = f.start(
                "publication.github",
                json!({"account":"fixture","repository":"owner/repo",
                    "commit":"a".repeat(40),"tree":"b".repeat(40),
                    "action":{"type":"merge_pr","number":3}}),
            );
            let store = &f.owner.store;
            let restored = NativeContext::restore_binding(&f.state, store, &run.run.id)
                .unwrap()
                .unwrap();
            assert_eq!(restored.factory_merge_grant, original);
            NativeContext::require_factory_merge_grant(store, &run.run.id, original.as_ref())
                .unwrap();
            let replacement = if original.is_some() {
                None
            } else {
                Some(&grant)
            };
            assert_eq!(
                NativeContext::require_factory_merge_grant(store, &run.run.id, replacement),
                Err(
                    "factory start already has a different merge grant; use a new start key".into()
                )
            );
            let mut invocation = crate::workflows::run::native_agent_test_support::invocation(&run);
            assert_eq!(
                restored.standing_covered(store, &invocation).unwrap(),
                original.is_some()
            );
            invocation.inputs.insert(
                "request".into(),
                json!({
                    "repository":"other/repo", "action":{"type":"merge_pr"}
                }),
            );
            assert!(!restored.standing_covered(store, &invocation).unwrap());
            invocation.inputs.insert(
                "request".into(),
                json!({
                    "repository":"owner/repo", "action":{"type":"mark_ready"}
                }),
            );
            assert!(!restored.standing_covered(store, &invocation).unwrap());
        }
    }
    // Catches a write-time allow that is only logged, a forged Owner answer,
    // or a receipt attributed to another effect after a restart.
    #[test]
    fn automatic_authority_is_durable_at_the_exact_write_recheck() {
        use crate::workflows::run::neutral_effects::{EffectCommand, NeutralEffect};
        use crate::workflows::run::neutral_runtime::NeutralHost;
        let mut f = crate::workflows::run::native_test_support::Fixture::new();
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        f.context = NativeContext::capture(
            &f.state,
            NativeCaller::Owner,
            &f.context.project,
            vec!["exact-tree".into()],
        )
        .unwrap();
        f.context.factory_merge_grant = Some(crate::workflows::trigger::StandingGrant {
            repository: "owner/repo".into(),
            actions: ["pr.merge_pr".into()].into(),
        });
        let run = f.start(
            "publication.github",
            json!({
                "account":"fixture", "repository":"owner/repo",
                "commit":"a".repeat(40), "tree":"b".repeat(40),
                "action":{"type":"merge_pr", "number":3}
            }),
        );
        let store = &f.owner.store;
        let restored = NativeContext::restore_binding(&f.state, store, &run.run.id)
            .unwrap()
            .unwrap();
        let invocation = crate::workflows::run::native_agent_test_support::invocation(&run);
        let effect =
            NeutralEffect::prepare(invocation.clone(), f.host.prepare(&invocation).unwrap())
                .unwrap();
        let key = effect.key.clone();
        f.owner
            .neutral_effect_command(
                &run.run.id,
                EffectCommand::Prepare {
                    effect: Box::new(effect),
                },
            )
            .unwrap();
        assert_eq!(
            restored
                .record_standing_authority(store, &invocation)
                .unwrap_err(),
            "automatic authority has no current exact effect"
        );
        f.owner
            .neutral_effect_command(&run.run.id, EffectCommand::Dispatch { key: key.clone() })
            .unwrap();
        assert!(
            restored
                .record_standing_authority(store, &invocation)
                .unwrap()
        );
        let snapshot = store.neutral_execution(&run.run.id).unwrap();
        let effect = snapshot.effect(&key).unwrap();
        let receipt = effect.automatic_authority.as_ref().unwrap();
        assert_eq!(
            (receipt.run.as_deref(), receipt.effect.as_deref()),
            (Some(run.run.id.as_str()), Some(key.digest.as_str()))
        );
        assert_eq!(
            (
                &*receipt.tool,
                &*receipt.rule,
                receipt.repository.as_deref()
            ),
            (
                "native.publication.github",
                "factory_merge_grant",
                Some("owner/repo")
            )
        );
        assert_eq!(effect.answer, None);
        assert_eq!(effect.answer_receipt, None);
        let sequence = snapshot.sequence;
        assert!(
            restored
                .record_standing_authority(store, &invocation)
                .unwrap()
        );
        assert_eq!(
            store.neutral_execution(&run.run.id).unwrap().sequence,
            sequence
        );
        let events = store.neutral_events_after(&run.run.id, 0, 500).unwrap();
        let receipts: Vec<_> = events.iter().filter(|event| matches!(&event.kind,
            crate::workflows::run::neutral::NeutralEventKind::Execution { command, .. }
                if matches!(command.as_ref(), crate::workflows::run::neutral_execution::NeutralExecutionCommand::Effect {
                    command: EffectCommand::RecordAuthority { .. }
                }))).collect();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipt.at_ms, receipts[0].at_ms);
        let reopened = crate::workflows::run::RunStore::open_at(store.database_path()).unwrap();
        assert_eq!(
            reopened
                .neutral_execution(&run.run.id)
                .unwrap()
                .effect(&key)
                .unwrap()
                .automatic_authority
                .as_ref(),
            Some(receipt)
        );
        for (field, mut wrong) in [
            ("run", receipt.clone()),
            ("effect", receipt.clone()),
            ("tool", receipt.clone()),
        ] {
            match field {
                "run" => wrong.run = Some("other-run".into()),
                "effect" => wrong.effect = Some("other-effect".into()),
                _ => wrong.tool = "other-handler".into(),
            }
            assert_eq!(
                snapshot
                    .decide_effect(
                        &EffectCommand::RecordAuthority {
                            key: key.clone(),
                            authority: wrong,
                        },
                        receipt.at_ms
                    )
                    .unwrap_err(),
                "automatic authority has no current exact effect"
            );
        }
        assert_eq!(
            snapshot
                .decide_effect(
                    &EffectCommand::RecordAuthority {
                        key: key.clone(),
                        authority: receipt.clone(),
                    },
                    snapshot.deadline_ms
                )
                .unwrap_err(),
            "automatic authority has no current exact effect"
        );
        let mut revoked = restored.clone();
        revoked.factory_merge_grant = None;
        assert!(
            !revoked
                .record_standing_authority(store, &invocation)
                .unwrap()
        );
        let mut foreign = invocation;
        foreign.inputs.insert(
            "request".into(),
            json!({"repository":"other/repo", "action":{"type":"merge_pr"}}),
        );
        assert!(!restored.record_standing_authority(store, &foreign).unwrap());
        f.owner
            .neutral_command(
                &run.run.id,
                "cancel-authority-test",
                sequence,
                crate::workflows::run::neutral_execution::NeutralExecutionCommand::Cancel,
            )
            .unwrap();
        assert_eq!(
            restored
                .record_standing_authority(store, &effect.invocation)
                .unwrap_err(),
            "automatic authority has no current exact effect"
        );
    }
}
