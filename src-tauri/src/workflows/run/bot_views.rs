//! Bot crew view uses the initiating identity retained at workflow start.
use super::RunStore;
use serde_json::{Value, json};
impl RunStore {
    pub(crate) fn bot_run_summaries(&self, sessions: &[String]) -> Result<Vec<Value>, String> {
        use super::neutral_effects::EffectOutcome;
        use super::neutral_execution::NeutralResult;
        let conn = self.connect()?;
        let mut query = conn.prepare("SELECT s.value_json FROM neutral_run_summaries s JOIN neutral_workflow_runs r ON r.id=s.run_id WHERE r.initiating_session IN (SELECT value FROM json_each(?1)) ORDER BY r.rowid DESC LIMIT 20").map_err(|error| error.to_string())?;
        let rows = query
            .query_map(
                [serde_json::to_string(sessions).map_err(|error| error.to_string())?],
                |row| row.get::<_, String>(0),
            )
            .map_err(|error| error.to_string())?;
        let mut runs = Vec::new();
        for row in rows {
            let summary: Value = serde_json::from_str(&row.map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
            let id = summary["id"].as_str().ok_or("workflow summary has no id")?;
            let mut work_item = Value::Null;
            let implementers = (|| -> Result<Vec<Value>, String> {
                let snapshot = self.neutral_execution(id)?;
                work_item = serde_json::to_value(&snapshot.run.request.handoff.work_item)
                    .map_err(|error| error.to_string())?;
                let mut implementers = Vec::new();
                for effect in snapshot
                    .effects
                    .values()
                    .filter(|effect| super::native_worker::owns(effect))
                {
                    let request = super::native_worker::Request::parse(&effect.invocation.inputs)?;
                    let status = match effect
                        .observation
                        .as_ref()
                        .map(|observation| &observation.outcome)
                    {
                        Some(EffectOutcome::Completed {
                            result: NeutralResult::Completed { outcome, .. },
                        }) => outcome.as_str(),
                        Some(EffectOutcome::Completed {
                            result: NeutralResult::Failed { .. },
                        }) => "failed",
                        Some(EffectOutcome::Uncertain { .. }) => "uncertain",
                        Some(EffectOutcome::Pending { .. }) => "running",
                        None if effect.dispatched => "running",
                        None => "queued",
                    };
                    implementers.push(
                        json!({"id":effect.key.digest, "name":request.name, "status":status}),
                    );
                }
                Ok(implementers)
            })()
            .unwrap_or_else(|error| {
                tracing::warn!(source="workflows",run_id=%id,%error,"Cannot read bot workflow crew");
                Vec::new()
            });
            runs.push(
                json!({"id":id, "title":summary["name"], "status":summary["status"]["type"],
                "workItem":work_item, "implementers":implementers}),
            );
        }
        Ok(runs)
    }
}

impl RunStore {
    /// Whether these sessions started story deliveries from `started` to `stopped`, and each
    /// of them went on after `stopped`: it dispatched a step or completed, or its story got a
    /// newer delivery. How the work ends does not matter, because a run reports its own end.
    pub(crate) fn deliveries_went_on(
        &self,
        sessions: &[String],
        started: i64,
        stopped: i64,
    ) -> Result<bool, String> {
        let conn = self.connect()?;
        let mut query = conn
            .prepare(
                "SELECT r.project,r.request_id,json_extract(s.value_json,'$.started_ms'),
                    (json_extract(s.value_json,'$.status.type')='completed'
                        AND json_extract(s.value_json,'$.updated_ms')>?3)
                    OR EXISTS (SELECT 1 FROM neutral_workflow_events e WHERE e.run_id=r.id
                        AND json_extract(e.event_json,'$.at_ms')>?3
                        AND 'dispatch' IN (json_extract(e.event_json,'$.kind.decision.type'),
                            json_extract(e.event_json,'$.kind.decision.decision.type')))
                 FROM neutral_workflow_runs r JOIN neutral_run_summaries s ON s.run_id=r.id
                 WHERE r.initiating_session IN (SELECT value FROM json_each(?1))
                    AND json_extract(s.value_json,'$.started_ms')>=?2",
            )
            .map_err(|error| error.to_string())?;
        let sessions = serde_json::to_string(sessions).map_err(|error| error.to_string())?;
        let rows = query
            .query_map(rusqlite::params![sessions, started, stopped], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|error| error.to_string())?;
        let story = |request: &str| {
            request
                .strip_prefix(super::plan_delivery::RUN_PREFIX)
                .and_then(|rest| rest.split_once(':'))
                .map(|(story, _)| story.to_owned())
        };
        let mut interrupted = rows
            .iter()
            .filter(|(_, _, at, _)| *at <= stopped)
            .peekable();
        Ok(interrupted.peek().is_some()
            && interrupted.all(|(project, request, _, went_on)| {
                story(request).is_some_and(|name| {
                    *went_on
                        || rows.iter().any(|(other, later, at, _)| {
                            *at > stopped
                                && other == project
                                && story(later).as_ref() == Some(&name)
                        })
                })
            }))
    }

    /// Only native verification effects produce TUIC gate cards; model text is never evidence.
    pub(crate) fn bot_gate_receipts(&self, runs: &[Value]) -> Result<Vec<Value>, String> {
        use super::neutral_effects::EffectOutcome;
        use super::neutral_execution::NeutralResult;
        let mut gates = Vec::new();
        for run in runs {
            let id = run["id"].as_str().ok_or("workflow summary has no id")?;
            let snapshot = match self.neutral_execution(id) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    tracing::warn!(source="workflows",run_id=%id,%error,"Cannot read bot workflow gates");
                    continue;
                }
            };
            for effect in snapshot.effects.values() {
                if effect.invocation.descriptor.handler.name != "native.verification.run" {
                    continue;
                }
                let Some(observation) = &effect.observation else {
                    continue;
                };
                let EffectOutcome::Completed {
                    result: NeutralResult::Completed { outputs, .. },
                } = &observation.outcome
                else {
                    continue;
                };
                let receipt: super::check::CheckReceipt = serde_json::from_value(
                    outputs
                        .get("receipt")
                        .cloned()
                        .ok_or("verification effect has no receipt")?,
                )
                .map_err(|error| error.to_string())?;
                gates.push(json!({"runId":id, "checkId":receipt.check_id, "script":serde_json::to_string(&receipt.argv).map_err(|error| error.to_string())?, "exitCode":receipt.exit_code, "durationMs":receipt.duration_ms}));
            }
        }
        Ok(gates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches one unreadable ledger hiding the workspace's other runs and gate cards.
    #[test]
    fn bot_workspace_keeps_runs_when_one_ledger_is_unreadable() {
        let (_dir, owner, run, _) = super::super::neutral_execution_tests::fixture(20, false);
        let store = &owner.store;
        let conn = store.connect().unwrap();
        conn.execute(
            "UPDATE neutral_workflow_runs SET initiating_session='bot' WHERE id=?1",
            [&run.run.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO neutral_workflow_runs(id,project,request_id,request_hash,contract_version,initiating_session)
             VALUES ('broken','/project','broken','invalid',1,'bot')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO neutral_run_summaries(run_id,project,active,sequence,value_json)
             VALUES ('broken','/project',0,1,?1)",
            [
                json!({"id":"broken","name":"Unreadable ledger","status":{"type":"failed"}})
                    .to_string(),
            ],
        )
        .unwrap();
        let runs = store.bot_run_summaries(&["bot".into()]).unwrap();
        assert_eq!(
            runs,
            vec![
                json!({"id":"broken","title":"Unreadable ledger","status":"failed",
                    "workItem":null,"implementers":[]}),
                json!({"id":run.run.id,"title":"execution","status":"running",
                    "workItem":null,"implementers":[]}),
            ]
        );
        assert_eq!(store.bot_gate_receipts(&runs).unwrap(), Vec::<Value>::new());
    }

    // N2 startup projection: a notice closes only when the bot took up its delivery again.
    // Catches: a notice that stays after a new delivery of the story, and a notice that
    // closes for a delivery of another story, a mail wake, or work that is no delivery.
    #[test]
    fn interruption_notice_closes_only_when_its_delivery_went_on() {
        use crate::acp::{AcpClientEvent, AcpConnectionId, AcpEventEnvelope, AcpTurnId};
        use crate::bots::{history, runtime};
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let path = crate::db::path(crate::db::TUIC_DB);
        let input = serde_json::from_value(json!({
            "name":"Build Bot", "botType":"orchestrator", "harness":"ego",
            "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
            "repositoryScope":"all_registered_read_write", "notesFolder":"/notes",
            "triggersPaused":false, "contractVersion":"1", "currentSessionBinding":"session-1"
        }))
        .unwrap();
        let bot = crate::bots::create_at(&path, input, 1).unwrap();
        let mut sequence = 0;
        let mut turn = |text: &str, at: i64| {
            let (connection_id, turn_id) = (AcpConnectionId::new(), AcpTurnId::new());
            for event in [
                AcpClientEvent::PromptSent { text: text.into() },
                AcpClientEvent::TurnStarted,
            ] {
                sequence += 1;
                let event = AcpEventEnvelope {
                    connection_id,
                    generation: 1,
                    sequence,
                    session_id: Some("session-1".into()),
                    turn_id: Some(turn_id),
                    event,
                };
                runtime::record_at(&path, &bot.id, "session-1", event, at).unwrap();
            }
        };
        let store = RunStore::open().unwrap();
        let run = |id: &str, story: &str, at: i64, status: &str, updated: i64| {
            let conn = store.connect().unwrap();
            conn.execute(
                "INSERT INTO neutral_workflow_runs(id,project,request_id,request_hash,contract_version,initiating_session)
                 VALUES (?1,'/tally','story-delivery:'||?2||':'||?1,'hash',1,'session-1')",
                [id, story],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO neutral_run_summaries(run_id,project,active,sequence,value_json)
                 VALUES (?1,'/tally',0,1,?2)",
                [
                    id.to_string(),
                    json!({"id":id,"status":{"type":status},"started_ms":at,"updated_ms":updated})
                        .to_string(),
                ],
            )
            .unwrap();
        };
        let open = || {
            history::open_interruptions_at(&path, &store)
                .unwrap()
                .into_iter()
                .map(|(_, _, _, reason, _)| reason)
                .collect::<Vec<_>>()
        };
        let count = "Interrupted request: Do the count story. Work was interrupted when TUIC stopped; result unknown. No work has been resumed.";
        let notes = "Interrupted request: Write the notes. Work was interrupted when TUIC stopped; result unknown. No work has been resumed.";

        turn("Do the count story", 10);
        run("first", "count", 11, "cancelled", 25);
        history::interrupted_at(&path, &bot.id, "TUIC", &[], 20).unwrap();
        assert_eq!(open(), [count]);
        turn(crate::pty::PEER_MAIL_WAKE, 21);
        run("other", "sum", 22, "running", 22);
        assert_eq!(open(), [count]);
        run("second", "count", 30, "running", 30);
        assert_eq!(open(), Vec::<String>::new());

        // Nothing links this request to a delivery, so only reading closes its notice.
        turn("Write the notes", 40);
        history::interrupted_at(&path, &bot.id, "TUIC", &[], 50).unwrap();
        run("third", "count", 60, "completed", 70);
        assert_eq!(open(), [notes]);

        // The same key returns the stopped run, so only its next step shows the resume. An
        // uncertain step that the restart records is no resume.
        turn("Do the sum story", 80);
        run("same", "sum", 81, "failed", 130);
        history::interrupted_at(&path, &bot.id, "TUIC", &[], 90).unwrap();
        let event = |id: &str, sequence: i64, at: i64, decision: Value| {
            store
                .connect()
                .unwrap()
                .execute(
                    "INSERT INTO neutral_workflow_events(run_id,sequence,command_id,event_json,sha256)
                     VALUES (?1,?2,?2,?3,'hash')",
                    rusqlite::params![
                        id,
                        sequence,
                        json!({"at_ms":at,"kind":{"type":"execution","decision":decision}}).to_string()
                    ],
                )
                .unwrap();
        };
        let sum = "Interrupted request: Do the sum story. Work was interrupted when TUIC stopped; result unknown. No work has been resumed.";
        event(
            "same",
            2,
            85,
            json!({"type":"effect","decision":{"type":"dispatch"}}),
        );
        event(
            "same",
            3,
            95,
            json!({"type":"effect","decision":{"type":"observe"}}),
        );
        assert_eq!(open(), [notes, sum]);
        event(
            "same",
            4,
            100,
            json!({"type":"effect","decision":{"type":"dispatch"}}),
        );
        assert_eq!(open(), [notes]);

        // Only the program of the bot ended. TUIC ran the delivery on without the bot, so its
        // next step does not show that the bot took up the rest of the request.
        turn("Do the mean story", 140);
        run("mean", "mean", 141, "running", 141);
        history::interrupted_at(&path, &bot.id, "ego", &[], 150).unwrap();
        let mean = "Interrupted request: Do the mean story. Work was interrupted when ego stopped; result unknown. No work has been resumed.";
        assert_eq!(open(), [notes, mean]);
        event(
            "mean",
            2,
            160,
            json!({"type":"effect","decision":{"type":"dispatch"}}),
        );
        assert_eq!(open(), [notes, mean]);
    }
}
