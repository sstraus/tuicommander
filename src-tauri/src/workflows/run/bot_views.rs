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
}
