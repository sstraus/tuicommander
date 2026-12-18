//! Hand receipts reuse bot_requests and the native launch/turn owners.
use super::*;
use crate::AppState;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Command {
    Targets {
        path: String,
    },
    Receipts {
        path: String,
    },
    Hand {
        path: String,
        target: String,
        work_item: Option<work::WorkItemRef>,
        branch: Option<String>,
        engagement_note: Option<String>,
    },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    id: String,
    label: String,
    kind: &'static str,
    disabled: bool,
    disabled_reason: Option<String>,
}
fn invalid(error: impl Into<String>) -> BotError {
    BotError::InvalidInput {
        error: error.into(),
    }
}
fn db_path() -> std::path::PathBuf {
    crate::db::path(crate::db::TUIC_DB)
}
fn project(path: &str) -> Result<String, BotError> {
    crate::progress::resolve_owning_project(Some(
        &tuic_git::git::canonical_repo_root(Path::new(path)).to_string_lossy(),
    ))
    .map(|path| path.to_string_lossy().into_owned())
    .map_err(store_error)
}
fn repository_covered(path: &str) -> bool {
    let registered = crate::config::load_repositories();
    registered["repos"].as_object().is_some_and(|repos| {
        repos
            .keys()
            .any(|root| project(root).ok().as_deref() == Some(path))
    })
}
fn target_reason(conn: &Connection, bot: &Bot) -> Result<Option<String>, BotError> {
    Ok(runtime::admission_reason(conn, bot)?.or_else(|| {
        bot.definition.validate().err().map(|error| match error {
            BotError::InvalidInput { error } => error,
            error => format!("{error:?}"),
        })
    }))
}
fn targets(path: &str) -> Result<Vec<Target>, BotError> {
    let covered = repository_covered(path);
    let bots = list_at(&db_path(), false)?;
    let conn = connect(&db_path())?;
    let agent_reason = match bots
        .iter()
        .find(|bot| bot.definition.bot_type == BotType::Orchestrator)
    {
        Some(bot) => target_reason(&conn, bot)?.map(|reason| format!("Orchestrator: {reason}")),
        None => Some("Create the Orchestrator bot before handing work to an agent".into()),
    };
    let mut targets = Vec::new();
    for bot in bots {
        let disabled_reason = if covered {
            target_reason(&conn, &bot)?
        } else {
            Some("Bot does not cover this repository".into())
        };
        targets.push(Target {
            id: format!("bot:{}", bot.id),
            label: bot.definition.name,
            kind: "bot",
            disabled: disabled_reason.is_some(),
            disabled_reason,
        });
    }
    for (_, profile) in crate::config::load_agents_config().saved_run_configs() {
        targets.push(Target {
            id: format!("agent:{}", profile.name),
            label: profile.name.clone(),
            kind: "agent",
            disabled: agent_reason.is_some(),
            disabled_reason: agent_reason.clone(),
        });
    }
    targets.sort_by_key(|target| (target.kind == "agent", target.label.to_lowercase()));
    Ok(targets)
}
fn record_dispatch_at(
    path: &Path,
    mut receipt: work::Request,
    result: Result<serde_json::Value, String>,
) -> Result<work::Request, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    match result {
        Ok(dispatch) => {
            receipt.source_object["dispatch"] = dispatch;
            receipt.state = work::RequestState::Working;
        }
        Err(error) => {
            history::append(
                &tx,
                &receipt.bot_id,
                "",
                history::HistoryContent::NeedsYou {
                    reason: format!("{}: {error}", receipt.reference.id),
                },
                crate::db::retention::now_ms(),
            )?;
            receipt.source_object["error"] = serde_json::json!(error);
            receipt.state = work::RequestState::NeedsYou;
        }
    }
    tx.execute(
        "UPDATE bot_requests SET source_json=?2,state=?3 WHERE id=?1",
        params![
            receipt
                .reference
                .id
                .trim_start_matches("R-")
                .parse::<i64>()
                .map_err(store_error)?,
            serde_json::to_string(&receipt.source_object).map_err(store_error)?,
            serde_json::to_value(receipt.state)
                .map_err(store_error)?
                .as_str(),
        ],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(receipt)
}
fn receipts(
    state: &AppState,
    path: &str,
) -> Result<std::collections::BTreeMap<String, work::Request>, BotError> {
    let conn = connect(&db_path())?;
    let mut query=conn.prepare("SELECT id FROM bot_requests WHERE json_extract(source_json,'$.handPath')=?1 ORDER BY id DESC").map_err(store_error)?;
    let ids = query
        .query_map([path], |row| row.get::<_, i64>(0))
        .map_err(store_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store_error)?;
    let mut receipts = std::collections::BTreeMap::new();
    for id in ids {
        let mut receipt = work::read_request(&conn, &format!("R-{id}"))?;
        let dispatch = &receipt.source_object["dispatch"];
        let mut lost_task = None;
        let status = if dispatch["kind"] == "agent" {
            // Worker terminal state is not persisted (decision 2026-12-18): the in-memory
            // task registry is empty after a restart, so a missing task needs the user.
            dispatch["task"].as_str().map(|id| match state.tasks.get(id) {
                Some(task) => match task.status {
                    crate::tasks::TaskStatus::Completed => work::RequestState::Done,
                    crate::tasks::TaskStatus::Working => work::RequestState::Working,
                    crate::tasks::TaskStatus::InputRequired
                    | crate::tasks::TaskStatus::Failed
                    | crate::tasks::TaskStatus::Cancelled => work::RequestState::NeedsYou,
                },
                None => {
                    lost_task = Some(format!(
                        "TUIC no longer tracks worker task {id}, probably after a restart. Check the worker's work, then hand it again if needed."
                    ));
                    work::RequestState::NeedsYou
                }
            })
        } else if dispatch["kind"] == "bot" {
            let session_id = dispatch["session"].as_str();
            let settled = session_id
                .map(|session| {
                    history::settled_receipt(&conn, &receipt.bot_id, session, &dispatch["turn"])
                })
                .transpose()?
                .flatten();
            if let Some(event) = settled {
                Some(match event {
                    crate::acp::AcpClientEvent::TurnSettled {
                        stop_reason: crate::acp::schema::StopReason::EndTurn,
                        ..
                    } => work::RequestState::Done,
                    _ => work::RequestState::NeedsYou,
                })
            } else {
                state
                    .acp
                    .chat_snapshots()
                    .into_iter()
                    .flat_map(|connection| connection.attachments)
                    .find(|attachment| {
                        Some(attachment.session_id.to_string().as_str()) == session_id
                    })
                    .and_then(|attachment| attachment.active_turn)
                    .map(|turn| {
                        if serde_json::to_value(turn.turn_id).ok().as_ref()
                            != Some(&dispatch["turn"])
                            || turn.state != crate::acp::AcpTurnState::Settled
                        {
                            work::RequestState::Working
                        } else if turn.stop_reason == Some(crate::acp::schema::StopReason::EndTurn)
                        {
                            work::RequestState::Done
                        } else {
                            work::RequestState::NeedsYou
                        }
                    })
            }
        } else {
            None
        };
        if let Some(status) = status
            && receipt.state == work::RequestState::Working
            && status != receipt.state
        {
            let changed = conn
                .execute(
                    "UPDATE bot_requests SET state=?2, source_json=CASE WHEN ?3 IS NULL THEN source_json ELSE json_set(source_json,'$.error',?3) END WHERE id=?1 AND state='working'",
                    params![
                        id,
                        serde_json::to_value(status).map_err(store_error)?.as_str(),
                        lost_task.as_deref()
                    ],
                )
                .map_err(store_error)?;
            if let Some(reason) = lost_task
                && changed == 1
            {
                history::append(
                    &conn,
                    &receipt.bot_id,
                    "",
                    history::HistoryContent::NeedsYou {
                        reason: format!("{}: {reason}", receipt.reference.id),
                    },
                    crate::db::retention::now_ms(),
                )?;
            }
            receipt = work::read_request(&conn, &receipt.reference.id)?;
        }
        if let Some(branch) = receipt.source_object["branch"].as_str() {
            receipts.entry(branch.to_owned()).or_insert(receipt);
        }
    }
    Ok(receipts)
}
pub(crate) async fn execute(
    state: &Arc<AppState>,
    command: Command,
) -> Result<serde_json::Value, BotError> {
    match command {
        Command::Targets { path } => tokio::task::spawn_blocking(move || {
            serde_json::to_value(targets(&project(&path)?)?).map_err(store_error)
        })
        .await
        .map_err(store_error)?,
        Command::Receipts { path } => {
            let state = Arc::clone(state);
            tokio::task::spawn_blocking(move || {
                serde_json::to_value(receipts(&state, &project(&path)?)?).map_err(store_error)
            })
            .await
            .map_err(store_error)?
        }
        Command::Hand {
            path,
            target,
            work_item,
            branch,
            engagement_note,
        } => {
            let path = tuic_ipc::paths::canonicalize_verbatim(&path).map_err(store_error)?;
            let path = path.to_string_lossy().into_owned();
            let project = project(&path)?;
            if work_item.is_none() && branch.is_none() {
                return Err(invalid("hand requires work_item or branch"));
            }
            if branch
                .as_ref()
                .is_some_and(|branch| branch.trim().is_empty())
            {
                return Err(invalid("branch must not be empty"));
            }
            let bots = list_at(&db_path(), false)?;
            let bot_target = bots.iter().find(|bot| {
                target == format!("bot:{}", bot.id)
                    || target == bot.id
                    || target.eq_ignore_ascii_case(&bot.definition.name)
            });
            let owner = bot_target
                .or_else(|| {
                    bots.iter()
                        .find(|bot| bot.definition.bot_type == BotType::Orchestrator)
                })
                .ok_or_else(|| {
                    invalid("create the Orchestrator bot before handing work to an agent")
                })?;
            let target = bot_target
                .map(|bot| format!("bot:{}", bot.id))
                .unwrap_or_else(|| {
                    format!("agent:{}", target.strip_prefix("agent:").unwrap_or(&target))
                });
            if bot_target.is_none() {
                let profile_name = target.trim_start_matches("agent:");
                crate::config::load_agents_config()
                    .require_named_run_config(profile_name)
                    .map_err(invalid)?;
            }
            let branch = branch.or_else(|| tuic_git::git::read_branch_from_head(Path::new(&path)));
            let reference = work_item.clone();
            let handoff = handoff::Handoff {
                work_item: reference.clone(),
                engagement_note: engagement_note.clone(),
            };
            // Branch work becomes a request reference because branch is not a source enum.
            if reference.is_some() {
                handoff.validate().map_err(invalid)?;
            } else if engagement_note
                .as_ref()
                .is_some_and(|note| note.chars().count() > handoff::NOTE_MAX_CHARS)
            {
                return Err(invalid(format!(
                    "engagement_note exceeds {} characters",
                    handoff::NOTE_MAX_CHARS
                )));
            }
            if bot_target.is_some() && !repository_covered(&project) {
                return Err(invalid("bot does not cover this repository"));
            }
            let text = match &reference {
                Some(item) => format!("Hand {}", serde_json::to_string(item).map_err(store_error)?),
                None => format!(
                    "Work on branch {} in {}",
                    branch.as_deref().unwrap_or_default(),
                    path
                ),
            };
            let receipt = work::execute_at(
                &db_path(),
                work::Command::Create {
                    bot_id: owner.id.clone(),
                    text,
                    source_object: serde_json::json!({"handPath":project,"cwd":path,"branch":branch,"workItem":reference,"target":target,"engagementNote":engagement_note}),
                },
            )?;
            let handoff = handoff::Handoff {
                work_item: Some(reference.unwrap_or_else(|| receipt.reference.clone())),
                engagement_note,
            };
            let result: Result<serde_json::Value,String>=async {
                runtime::admit_at(&db_path(),&owner.id,crate::db::retention::now_ms()).map_err(|error|error.to_string())?;
                if let Some(bot)=bot_target {
                    let prompt=handoff.prompt("Work on the referenced item.",None)?;
                    let (live,turn)=runtime::BotRuntime::submit_bound(state,bot.id.clone(),prompt).await.map_err(|error|error.to_string())?;
                    Ok(serde_json::json!({"kind":"bot","session":live.session_id,"turn":turn}))
                } else {
                    let mut request=crate::launch_service::spawn::SpawnRequest::new("Work on the referenced item.".into());
                    request.handoff=handoff;request.agent_type=Some(target.trim_start_matches("agent:").into());request.cwd=Some(path.clone());
                    let parent=owner.id.clone();let state=state.clone();let session=uuid::Uuid::new_v4().to_string();
                    let child=tokio::task::spawn_blocking(move||crate::launch_service::spawn::spawn_with_identity(&state,crate::launch_service::Authority::Internal,&request,None,None,Some((&session,Some(&parent))))).await.map_err(|error|error.to_string())?.map_err(|error|error.to_string())?;
                    Ok(serde_json::json!({"kind":"agent","session":child.session_id,"task":child.task_id}))
                }
            }.await;
            let receipt = record_dispatch_at(&db_path(), receipt, result)?;
            crate::boss_attention::changed(state);
            serde_json::to_value(receipt).map_err(store_error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: offered profiles cannot dispatch, readiness reads write refusal history,
    // or definition validation makes a previously saved unsupported harness unrecoverable.
    #[test]
    fn hand_targets_report_prerequisites_and_legacy_bots_remain_repairable() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        std::fs::write(
            root.path().join("agents.json"),
            r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
        )
        .unwrap();
        let path = db_path();
        let profile = || {
            serde_json::to_value(
                targets("/unregistered")
                    .unwrap()
                    .into_iter()
                    .find(|target| target.id == "agent:worker")
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            profile(),
            serde_json::json!({
                "id":"agent:worker", "label":"worker", "kind":"agent", "disabled":true,
                "disabledReason":"Create the Orchestrator bot before handing work to an agent"
            })
        );
        for harness in ["unsupported", "EGO", " ego"] {
            let mut definition = super::super::tests::input(BotType::Orchestrator);
            definition.harness = harness.into();
            assert_eq!(
                create_at(&path, definition, 1).err().unwrap(),
                invalid("Bot lifecycle requires the ACP ego harness")
            );
        }
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        assert_eq!(
            profile()["disabledReason"],
            "Orchestrator: Bot triggers are paused"
        );
        let mut definition = bot.definition;
        definition.triggers_paused = false;
        update_at(&path, &bot.id, definition.clone(), 2).unwrap();
        // A saved, unpaused Orchestrator need not already have an ACP connection.
        assert_eq!(
            profile(),
            serde_json::json!({
                "id":"agent:worker", "label":"worker", "kind":"agent", "disabled":false,
                "disabledReason":null
            })
        );
        let conn = connect(&path).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM bot_runtime", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            history::history_at(&path, &bot.id).unwrap().entries.len(),
            0
        );
        conn.execute(
            "INSERT INTO bot_runtime(bot_id,fault) VALUES(?1,'History is incomplete')",
            [&bot.id],
        )
        .unwrap();
        assert_eq!(
            profile()["disabledReason"],
            "Orchestrator: History is incomplete"
        );
        conn.execute("DELETE FROM bot_runtime WHERE bot_id=?1", [&bot.id])
            .unwrap();
        // This document represents an unsupported definition saved before validation existed.
        conn.execute(
            "UPDATE bots SET document_json=json_set(document_json,'$.harness','unsupported') WHERE id=?1",
            [&bot.id],
        )
        .unwrap();
        assert_eq!(
            get_at(&path, &bot.id).unwrap().definition.harness,
            "unsupported"
        );
        assert_eq!(list_at(&path, false).unwrap().len(), 1);
        assert_eq!(
            profile()["disabledReason"],
            "Orchestrator: Bot lifecycle requires the ACP ego harness"
        );
        let legacy = get_at(&path, &bot.id).unwrap();
        assert_eq!(
            update_at(&path, &bot.id, legacy.definition, 3)
                .err()
                .unwrap(),
            invalid("Bot lifecycle requires the ACP ego harness")
        );
        let repaired = update_at(&path, &bot.id, definition, 4).unwrap();
        assert_eq!(repaired.definition.harness, "ego");
        assert_eq!(
            repaired.definition.current_session_binding.as_deref(),
            Some("session-1")
        );
        assert_eq!(profile()["disabledReason"], serde_json::Value::Null);
        let bot_target = targets("/unregistered")
            .unwrap()
            .into_iter()
            .find(|target| target.id == format!("bot:{}", bot.id))
            .unwrap();
        assert_eq!(
            serde_json::to_value(bot_target).unwrap(),
            serde_json::json!({
                "id":format!("bot:{}",bot.id), "label":"orchestrator", "kind":"bot", "disabled":true,
                "disabledReason":"Bot does not cover this repository"
            })
        );
        conn.execute(
            "UPDATE bots SET document_json=json_set(document_json,'$.harness','unsupported') WHERE id=?1",
            [&bot.id],
        )
        .unwrap();
        assert_eq!(delete_at(&path, &bot.id, 5).unwrap().deleted_ms, Some(5));
        assert_eq!(profile()["disabled"], true);
    }

    // Catches: a refused dispatch exposes Rust Debug syntax in its receipt and retained history.
    #[tokio::test]
    async fn refused_hand_dispatch_returns_readable_receipt_and_history() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        std::fs::write(
            root.path().join("agents.json"),
            r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
        )
        .unwrap();
        let bot = create_at(
            &db_path(),
            super::super::tests::input(BotType::Orchestrator),
            1,
        )
        .unwrap();
        let response = execute(
            &state,
            Command::Hand {
                path: root.path().to_string_lossy().into_owned(),
                target: "agent:worker".into(),
                work_item: None,
                branch: Some("feat/review".into()),
                engagement_note: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(response["state"], "needs_you");
        assert_eq!(response["sourceObject"]["error"], "Bot triggers are paused");
        assert_eq!(
            response["reference"],
            serde_json::json!({"source":"request", "id":"R-1"})
        );
        let entries = history::history_at(&db_path(), &bot.id).unwrap().entries;
        let reasons: Vec<_> = entries
            .iter()
            .filter_map(|entry| match &entry.content {
                history::HistoryContent::NeedsYou { reason } => Some(reason.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            reasons,
            ["Bot triggers are paused", "R-1: Bot triggers are paused"]
        );
    }

    // Catches: dispatch failure drops a receipt, overwrites its source, or persists mismatched state.
    #[test]
    fn hand_receipts_retain_sources_and_dispatch_failures() {
        let dir = tempfile::Builder::new()
            .tempdir_in(crate::test_support::test_temp_root())
            .unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        let source = serde_json::json!({"handPath":"/repo","branch":"fix/build","target":"agent:worker","workItem":{"source":"issue","id":"42"}});
        let queued = work::execute_at(
            &path,
            work::Command::Create {
                bot_id: bot.id.clone(),
                text: "Hand issue 42".into(),
                source_object: source.clone(),
            },
        )
        .unwrap();
        assert_eq!(queued.reference.id, "R-1");
        let failed =
            record_dispatch_at(&path, queued, Err("Profile is unavailable".into())).unwrap();
        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            serde_json::json!({
                "reference":{"source":"request","id":"R-1"}, "botId":bot.id, "text":"Hand issue 42",
                "state":"needs_you", "sourceObject":{"handPath":"/repo","branch":"fix/build","target":"agent:worker","workItem":{"source":"issue","id":"42"},"error":"Profile is unavailable"}
            })
        );
        let saved = work::execute_at(&path, work::Command::Get { id: "R-1".into() }).unwrap();
        assert_eq!(
            serde_json::to_value(saved).unwrap(),
            serde_json::to_value(failed).unwrap()
        );
        let queued = work::execute_at(
            &path,
            work::Command::Create {
                bot_id: bot.id,
                text: "Hand branch".into(),
                source_object: source,
            },
        )
        .unwrap();
        let dispatched = record_dispatch_at(
            &path,
            queued,
            Ok(serde_json::json!({"kind":"agent","session":"s-1","task":"t-1"})),
        )
        .unwrap();
        assert_eq!(dispatched.reference.id, "R-2");
        assert_eq!(dispatched.state, work::RequestState::Working);
        assert_eq!(
            dispatched.source_object["dispatch"],
            serde_json::json!({"kind":"agent","session":"s-1","task":"t-1"})
        );
    }

    // Catches: after a restart the in-memory task registry is empty and an agent-hand
    // receipt stays `working` forever instead of asking the user, with no reason shown.
    #[test]
    fn agent_hand_with_lost_worker_task_resolves_to_needs_you() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let restarted = crate::state::tests_support::make_test_app_state_in(root.path());
        let bot = create_at(
            &db_path(),
            super::super::tests::input(BotType::Orchestrator),
            1,
        )
        .unwrap();
        let queued = work::execute_at(
            &db_path(),
            work::Command::Create {
                bot_id: bot.id.clone(),
                text: "Hand branch".into(),
                source_object: serde_json::json!({"handPath":"/repo","branch":"fix/a"}),
            },
        )
        .unwrap();
        record_dispatch_at(
            &db_path(),
            queued,
            Ok(serde_json::json!({"kind":"agent","session":"s-1","task":"t-lost"})),
        )
        .unwrap();
        let reason = "TUIC no longer tracks worker task t-lost, probably after a restart. Check the worker's work, then hand it again if needed.";
        let polled = receipts(&restarted, "/repo").unwrap();
        assert_eq!(
            serde_json::to_value(&polled["fix/a"]).unwrap(),
            serde_json::json!({
                "reference":{"source":"request","id":"R-1"}, "botId":bot.id, "text":"Hand branch",
                "state":"needs_you", "sourceObject":{"handPath":"/repo","branch":"fix/a",
                "dispatch":{"kind":"agent","session":"s-1","task":"t-lost"},"error":reason}
            })
        );
        // A second poll keeps the state and adds no second Needs-you entry.
        receipts(&restarted, "/repo").unwrap();
        let reasons: Vec<_> = history::history_at(&db_path(), &bot.id)
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|entry| match entry.content {
                history::HistoryContent::NeedsYou { reason } => Some(reason),
                _ => None,
            })
            .collect();
        assert_eq!(reasons, [format!("R-1: {reason}")]);
    }

    // Catches: `tuic hand worker --story X` run inside a linked worktree collapses the path to
    // the main checkout, so the receipt chip lands on the main checkout's branch and the agent
    // launches there instead of in the worktree that holds the work.
    #[tokio::test]
    async fn hand_from_linked_worktree_keeps_the_worktree_branch() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        std::fs::write(
            root.path().join("agents.json"),
            r#"{"agents":{"codex":{"run_configs":[{"name":"worker","command":"codex"}]}}}"#,
        )
        .unwrap();
        // Paused triggers make admission fail, so the hand records a receipt without spawning.
        create_at(
            &db_path(),
            super::super::tests::input(BotType::Orchestrator),
            1,
        )
        .unwrap();
        let repo = root.path().join("repo");
        let worktree = root.path().join("repo__wt");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let status = tuic_ipc::process::background_command("git")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/x",
            worktree.to_str().unwrap(),
        ]);
        let receipt = execute(
            &state,
            Command::Hand {
                path: worktree.to_string_lossy().into_owned(),
                target: "agent:worker".into(),
                work_item: Some(work::WorkItemRef {
                    source: work::Source::Story,
                    id: "S-1".into(),
                }),
                branch: None,
                engagement_note: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(receipt["state"], "needs_you");
        assert_eq!(receipt["sourceObject"]["branch"], "feat/x");
        // Production keeps the verbatim Windows spelling here (story 3581-da01).
        assert_eq!(
            receipt["sourceObject"]["cwd"],
            tuic_ipc::paths::canonicalize_verbatim(&worktree)
                .unwrap()
                .to_string_lossy()
                .as_ref()
        );
        // Production keeps the verbatim Windows spelling here (story 3581-da01).
        assert_eq!(
            receipt["sourceObject"]["handPath"],
            tuic_ipc::paths::canonicalize_verbatim(&repo)
                .unwrap()
                .to_string_lossy()
                .as_ref()
        );
    }

    // Catches: a misspelled agent profile creates an orphan receipt and Needs-you history.
    #[tokio::test]
    async fn unknown_agent_target_creates_no_receipt_or_history() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        create_at(
            &db_path(),
            super::super::tests::input(BotType::Orchestrator),
            1,
        )
        .unwrap();
        let conn = connect(&db_path()).unwrap();
        let counts = || {
            conn.query_row(
                "SELECT (SELECT COUNT(*) FROM bot_requests), (SELECT COUNT(*) FROM bot_history)",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .unwrap()
        };
        let before = counts();
        let result = execute(
            &state,
            Command::Hand {
                path: root.path().to_string_lossy().into_owned(),
                target: "agent:missing-profile".into(),
                work_item: None,
                branch: Some("feat/x".into()),
                engagement_note: None,
            },
        )
        .await;
        assert!(
            matches!(result, Err(BotError::InvalidInput { error }) if error.contains("missing-profile"))
        );
        assert_eq!(counts(), before);
        assert_eq!(before.0, 0);
    }
}
