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
        }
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
            bound: None,
            created_story_ids: None,
        };
        context.current(None)?;
        Ok(Some(context))
    }
}
