//! ACP ownership in the existing worker journal. No runtime is enabled here.
use super::*;
use crate::acp::schema as acp;
use std::time::Duration;

fn attachment(record: &Record) -> Result<Option<&AcpWorkerAttachment>, String> {
    match &record
        .worker
        .as_ref()
        .ok_or("launch is not a workflow worker")?
        .transport
    {
        WorkerTransport::Acp { attachment } => Ok(attachment.as_ref()),
        WorkerTransport::Pty => Err("workflow worker is not an ACP launch".into()),
    }
}

fn snapshot(
    state: &AppState,
    binding: &AcpWorkerAttachment,
) -> Result<crate::acp::AcpConnectionSnapshot, String> {
    let snapshot = state
        .acp
        .snapshot(binding.connection_id)
        .map_err(|error| error.message)?;
    if snapshot.generation != binding.generation
        || !snapshot
            .attachments
            .iter()
            .any(|session| session.session_id.to_string() == binding.session_id)
    {
        return Err("worker ACP connection generation or attachment differs".into());
    }
    Ok(snapshot)
}

fn stopped_receipt(
    journal: &Journal,
    key: &str,
    attempt: &str,
    record: &Record,
) -> Result<Option<Value>, String> {
    Ok(Some(json!({
        "attempt": attempt,
        "session_id": record.session_id,
        "tuic_session": record.session_id,
        "report": super::worker::report(&journal.open()?, key)?,
        "stopped": true,
    })))
}

/// The caller holds the journal's attempt lock across every await. Seal intake before
/// touching the transport; a timeout or unknown connection cannot become stop proof.
pub(super) async fn stop_locked(
    state: &Arc<AppState>,
    run: &str,
    attempt: &str,
    key: &str,
) -> Result<Option<Value>, String> {
    let path = state.data_dir.join(crate::db::TUIC_DB);
    let sealed = {
        let path = path.clone();
        let run = run.to_owned();
        let key = key.to_owned();
        tokio::task::spawn_blocking(move || {
            let journal = Journal(path);
            loop {
                let Some(mut record) = journal.by_key(&key)? else {
                    return Ok(None);
                };
                attachment(&record)?;
                let worker = record.worker.as_mut().expect("validated worker");
                if worker.run.as_ref().is_none_or(|owner| owner.id != run) {
                    return Ok(None);
                }
                if worker.closed {
                    return Ok::<_, String>(Some(record));
                }
                worker.closed = true;
                if journal.try_save(&key, &mut record)? {
                    return Ok(Some(record));
                }
            }
        })
        .await
        .map_err(|error| format!("worker ACP seal task: {error}"))??
    };
    let Some(record) = sealed else {
        return Ok(None);
    };
    let evidence = record.worker.as_ref().expect("sealed worker");
    if !evidence.stopped {
        if let Some(binding) = attachment(&record)? {
            let current = snapshot(state, binding)?;
            if current.settlement.is_none() {
                // Cancellation is cooperative; only the supervised shutdown proves stop.
                let _ = tokio::time::timeout(
                    Duration::from_secs(1),
                    state.acp.cancel(
                        binding.connection_id,
                        acp::SessionId::new(binding.session_id.clone()),
                    ),
                )
                .await;
            }
            let stopped = state
                .acp
                .kill(binding.connection_id)
                .await
                .map_err(|error| error.message)?;
            if stopped.connection_id != binding.connection_id
                || stopped.generation != binding.generation
            {
                return Err("worker ACP shutdown differs from its retained transport".into());
            }
        } else if !matches!(record.stage.as_str(), "reserved" | "selected") {
            return Err("worker ACP launch has no bound transport stop proof".into());
        }
    }
    let run = run.to_owned();
    let key = key.to_owned();
    let attempt = attempt.to_owned();
    tokio::task::spawn_blocking(move || {
        let journal = Journal(path);
        loop {
            let mut latest = journal
                .by_key(&key)?
                .ok_or("worker ACP launch disappeared")?;
            if attachment(&latest)? != attachment(&record)?
                || latest.session_id != record.session_id
            {
                return Err("worker ACP ownership changed during shutdown".into());
            }
            let worker = latest.worker.as_mut().expect("validated worker");
            if !worker.closed || worker.run.as_ref().is_none_or(|owner| owner.id != run) {
                return Err("worker ACP stop owner differs".into());
            }
            if worker.stopped {
                return stopped_receipt(&journal, &key, &attempt, &latest);
            }
            worker.stopped = true;
            if journal.try_save(&key, &mut latest)? {
                return stopped_receipt(&journal, &key, &attempt, &latest);
            }
        }
    })
    .await
    .map_err(|error| format!("worker ACP stop checkpoint: {error}"))?
}

/// Snapshot lookup is evidence only. A missing manager entry after restart is unknown,
/// not a process exit, and never authorizes a replacement or workspace release.
pub(super) fn receipt(
    state: &AppState,
    journal: &Journal,
    key: &str,
    mut record: Record,
    now: i64,
    close: bool,
) -> Result<Option<WorkerReceipt>, String> {
    loop {
        let observed = attachment(&record)?.and_then(|binding| snapshot(state, binding).ok());
        let live = observed
            .as_ref()
            .is_some_and(|snapshot| snapshot.settlement.is_none());
        let exited = observed
            .as_ref()
            .is_some_and(|snapshot| snapshot.settlement.is_some());
        let attached = observed.as_ref().and_then(|snapshot| {
            snapshot.attachments.iter().find(|session| {
                attachment(&record)
                    .ok()
                    .flatten()
                    .is_some_and(|binding| session.session_id.to_string() == binding.session_id)
            })
        });
        let attention = attached.and_then(|session| {
            (!session.pending_permission_ids.is_empty()
                || !session.pending_elicitation_ids.is_empty())
            .then(|| "awaiting_input".to_owned())
        });
        let idle = live && attached.is_some_and(|session| session.at_rest() || attention.is_some());
        let worker = record.worker.as_mut().expect("validated worker");
        let idle_since_ms = idle.then(|| worker.idle_since_ms.unwrap_or(now));
        let changed = worker.idle_since_ms != idle_since_ms
            || ((close || exited) && !worker.closed)
            || (exited && !worker.stopped);
        worker.idle_since_ms = idle_since_ms;
        worker.closed |= close || exited;
        // The manager retains only a bounded tail of settlements. Checkpoint exact
        // transport exit while it is observable, before later connections evict it.
        worker.stopped |= exited;
        if changed && !journal.try_save(key, &mut record)? {
            record = journal
                .by_key(key)?
                .ok_or("worker ACP launch disappeared")?;
            continue;
        }
        let worker = record.worker.as_ref().expect("validated worker");
        return Ok(Some(WorkerReceipt {
            acp: true,
            stopped: worker.stopped,
            session_id: record.session_id.clone(),
            tuic_session: record.session_id.clone(),
            live,
            exited,
            not_started: matches!(record.stage.as_str(), "reserved" | "selected")
                && attachment(&record)?.is_none(),
            started_ms: worker.started_ms,
            idle_since_ms,
            attention,
            report: super::worker::report(&journal.open()?, key)?,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTEMPT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const PEER: &str = "550e8400-e29b-41d4-a716-446655440b22";

    fn record(stage: &str, binding: Option<AcpWorkerAttachment>) -> Record {
        let mut worker = WorkerEvidence::new(WorkerRun {
            id: "run".into(),
            project: "project".into(),
        });
        worker.transport = WorkerTransport::Acp {
            attachment: binding,
        };
        Record {
            launch_id: "launch".into(),
            owner_scope: Some("workflow-worker".into()),
            pty_process_id: None,
            digest: "request-fingerprint".into(),
            session_id: PEER.into(),
            stage: stage.into(),
            workspace_path: None,
            child: None,
            prompt_handoff: false,
            reason: None,
            revision: 0,
            worker: Some(worker),
        }
    }

    fn message(sender: &str, id: &str) -> crate::state::AgentMessage {
        crate::state::AgentMessage {
            id: id.into(),
            from_tuic_session: sender.into(),
            from_name: "worker".into(),
            content: "Finished".into(),
            report: Some(serde_json::from_value(json!({"state":"ready"})).unwrap()),
            timestamp: 1,
            delivered_via_channel: false,
        }
    }

    // Catches: absent ACP inventory being treated as PTY exit and releasing a checkout.
    #[tokio::test]
    async fn unknown_acp_worker_retains_report_owner_without_stop_proof() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
        let key = launch_key(false, "workflow-worker", ATTEMPT);
        journal
            .reserve(&key, record("spawn_started", None))
            .unwrap();
        assert_eq!(
            accept_worker_report(&state, ATTEMPT, message("another-peer", "foreign")),
            Err("report sender is not the bound workflow worker".into())
        );
        assert_eq!(
            accept_worker_report(&state, ATTEMPT, message(PEER, "first")),
            Ok("first".into())
        );
        assert_eq!(
            accept_worker_report(&state, ATTEMPT, message(PEER, "second")),
            Ok("first".into())
        );
        let receipt = worker_receipt(&state, ATTEMPT, 100, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            json!({"acp":receipt.acp,"live":receipt.live,"exited":receipt.exited,
            "stopped":receipt.stopped,"not_started":receipt.not_started,
            "report_id":receipt.report.unwrap().message_id}),
            json!({"acp":true,"live":false,"exited":false,"stopped":false,
                "not_started":false,"report_id":"first"})
        );
        assert_eq!(
            stop_worker(&state, "run", ATTEMPT).await,
            Err("worker ACP launch has no bound transport stop proof".into())
        );
    }

    // Catches: an unproven stop leaving report intake open for a late completion.
    #[tokio::test]
    async fn unbound_acp_worker_stop_seals_late_report_intake() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
        let key = launch_key(false, "workflow-worker", ATTEMPT);
        journal
            .reserve(&key, record("spawn_started", None))
            .unwrap();
        assert_eq!(
            stop_worker(&state, "run", ATTEMPT).await,
            Err("worker ACP launch has no bound transport stop proof".into())
        );
        assert_eq!(
            accept_worker_report(&state, ATTEMPT, message(PEER, "late")),
            Err("workflow worker attempt is closed".into())
        );
    }

    // Catches: cancellation before launch failing to seal intake or losing durable stop proof.
    #[tokio::test]
    async fn reserved_acp_worker_stop_is_run_bound_sealed_and_repeatable() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let journal = Journal(state.data_dir.join(crate::db::TUIC_DB));
        let key = launch_key(false, "workflow-worker", ATTEMPT);
        journal.reserve(&key, record("reserved", None)).unwrap();
        assert_eq!(
            stop_worker(&state, "another-run", ATTEMPT).await.unwrap(),
            None
        );
        let expected = Some(json!({"attempt":ATTEMPT,"session_id":PEER,
            "tuic_session":PEER,"report":null,"stopped":true}));
        assert_eq!(stop_worker(&state, "run", ATTEMPT).await.unwrap(), expected);
        assert_eq!(stop_worker(&state, "run", ATTEMPT).await.unwrap(), expected);
        let receipt = worker_receipt(&state, ATTEMPT, 100, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (receipt.live, receipt.exited, receipt.stopped),
            (false, false, true)
        );
        assert_eq!(
            accept_worker_report(&state, ATTEMPT, message(PEER, "late")),
            Err("report sender is not the bound workflow worker".into())
        );
    }
}
