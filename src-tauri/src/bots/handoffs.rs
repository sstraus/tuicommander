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
    Trail {
        receipt: String,
    },
    RecordAnswer {
        receipt: String,
        attempt: String,
        question: String,
        answerer: String,
        text: String,
        routed_to_user: bool,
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
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Trail {
    receipts: Vec<work::Request>,
    pending_questions: usize,
    first_pending_question: Option<String>,
}

/// The question and answer trail of one receipt's attempt. A replacement hand
/// keeps its own receipt and trail; evidence is never merged across them.
fn trail_at(path: &Path, state: &AppState, id: &str) -> Result<Trail, BotError> {
    let conn = connect(path)?;
    let receipt = project_receipt(&conn, state, work::read_request(&conn, id)?)?;
    let attempt = handoff_attempts::attempt(&receipt)?;
    let pending: Vec<_> = attempt
        .iter()
        .flat_map(|attempt| {
            attempt
                .questions
                .iter()
                .filter(|question| question.answer.is_none())
                .map(move |question| format!("{}:{}", attempt.id, question.id))
        })
        .collect();
    Ok(Trail {
        receipts: attempt.is_some().then_some(receipt).into_iter().collect(),
        pending_questions: pending.len(),
        first_pending_question: pending.into_iter().next(),
    })
}

fn invalid(error: impl Into<String>) -> BotError {
    BotError::InvalidInput {
        error: error.into(),
    }
}
/// Keep reconciliation from declaring a launch lost while its receipt is
/// being created or spawn is in flight. Drop also covers a cancelled caller.
struct LaunchGuard<'a> {
    launching: &'a dashmap::DashSet<String>,
    id: String,
}
impl Drop for LaunchGuard<'_> {
    fn drop(&mut self) {
        self.launching.remove(&self.id);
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
    // Native questions can arrive before spawn returns. Merge into the current
    // receipt rather than overwriting the exchange with the pre-spawn snapshot.
    receipt = work::read_request(&tx, &receipt.reference.id)?;
    match result {
        Ok(dispatch) => {
            receipt.source_object["dispatch"] = dispatch;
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
        }
    }
    tx.execute(
        "UPDATE bot_requests SET source_json=?2 WHERE id=?1",
        params![
            receipt
                .reference
                .id
                .trim_start_matches("R-")
                .parse::<i64>()
                .map_err(store_error)?,
            serde_json::to_string(&receipt.source_object).map_err(store_error)?,
        ],
    )
    .map_err(store_error)?;
    tx.commit().map_err(store_error)?;
    Ok(receipt)
}
/// Save terminal task evidence before its in-memory registry can expire.
pub(crate) fn finish_session(state: &AppState, session: &str) -> Result<(), BotError> {
    // Suspend and quit end a process, not its task: the worker can resume.
    if state
        .session_maps
        .exit_reasons
        .get(session)
        .is_some_and(|reason| matches!(reason.value().as_str(), "suspended" | "app_quit"))
    {
        return Ok(());
    }
    let Some(task) = state.tasks.for_session(session) else {
        return Ok(());
    };
    use crate::tasks::TaskStatus;
    let (status, error) = match task.status {
        TaskStatus::Completed => ("done", None),
        TaskStatus::Failed | TaskStatus::Cancelled => (
            "needs_you",
            Some(
                task.error
                    .or(task.status_message)
                    .unwrap_or_else(|| "Worker stopped before the hand finished".into()),
            ),
        ),
        _ => return Ok(()),
    };
    let path = db_path();
    if !path.exists() {
        return Ok(());
    }
    connect(&path)?.execute(
        "UPDATE bot_requests SET state=?2, source_json=CASE WHEN ?3 IS NULL THEN json_remove(source_json,'$.error') ELSE json_set(source_json,'$.error',?3) END WHERE state!='done' AND json_type(source_json,'$.handPath')='text' AND (json_extract(source_json,'$.attempt.workerSession')=?1 OR json_extract(source_json,'$.dispatch.session')=?1)",
        params![session, status, error],
    ).map_err(store_error)?;
    Ok(())
}

/// A hand is a dispatch record plus current worker evidence. This projection
/// never saves inferred state, history, or a second copy of a worker report.
pub(super) fn project_receipt(
    conn: &Connection,
    state: &AppState,
    mut receipt: work::Request,
) -> Result<work::Request, BotError> {
    use work::RequestState::{Done, NeedsYou, Queued, Working};
    if receipt.state == Done || receipt.source_object.get("handPath").is_none() {
        return Ok(receipt);
    }
    let dispatch = &receipt.source_object["dispatch"];
    let attempt = handoff_attempts::attempt(&receipt)?;
    let (status, reason) = if dispatch.is_null()
        && let Some(error) = receipt.source_object["error"].as_str()
    {
        (NeedsYou, Some(error.to_owned()))
    } else if dispatch.is_null()
        && receipt.source_object["launch"]
            .as_str()
            .is_some_and(|id| state.bots.launching.contains(id))
    {
        (Queued, None)
    } else if dispatch["kind"] == "agent" || attempt.is_some() {
        let task = dispatch["task"]
            .as_str()
            .and_then(|id| state.tasks.get(id))
            .or_else(|| {
                attempt
                    .as_ref()
                    .and_then(|attempt| state.tasks.for_session(&attempt.worker_session))
            });
        match task {
            Some(task) => match task.status {
                crate::tasks::TaskStatus::Completed => (Done, None),
                crate::tasks::TaskStatus::Working => (Working, None),
                crate::tasks::TaskStatus::InputRequired => (NeedsYou, Some(task.status_message.unwrap_or_else(|| "Worker needs input".into()))),
                crate::tasks::TaskStatus::Failed | crate::tasks::TaskStatus::Cancelled => (NeedsYou, Some(task.error.or(task.status_message).unwrap_or_else(|| "Worker stopped before the hand finished".into()))),
            },
            None if attempt.as_ref().is_some_and(|attempt| state.bots.launching.contains(&attempt.id) || state.live_pty_for_peer(&attempt.worker_session).is_some()) => (Working, None),
            None => (NeedsYou, Some(receipt.source_object["error"].as_str().unwrap_or("Worker evidence is unavailable, possibly after a restart. Check the worker's work before handing it again.").into())),
        }
    } else if dispatch["kind"] == "bot" {
        let session = dispatch["session"].as_str();
        let settled = session
            .map(|session| {
                history::settled_receipt(conn, &receipt.bot_id, session, &dispatch["turn"])
            })
            .transpose()?
            .flatten();
        match settled {
            Some(crate::acp::AcpClientEvent::TurnSettled {
                stop_reason: crate::acp::schema::StopReason::EndTurn,
                ..
            }) => (Done, None),
            Some(crate::acp::AcpClientEvent::TurnFailed { message, .. }) => {
                (NeedsYou, Some(message))
            }
            Some(crate::acp::AcpClientEvent::TurnSettled { stop_reason, .. }) => (
                NeedsYou,
                Some(format!("Bot turn ended with {stop_reason:?}")),
            ),
            Some(_) => (
                NeedsYou,
                Some("Bot turn stopped before the hand finished".into()),
            ),
            None => {
                let active = state
                    .acp
                    .chat_snapshots()
                    .into_iter()
                    .flat_map(|connection| connection.attachments)
                    .find(|attachment| Some(attachment.session_id.to_string().as_str()) == session)
                    .and_then(|attachment| attachment.active_turn)
                    .filter(|turn| {
                        serde_json::to_value(turn.turn_id).ok().as_ref() == Some(&dispatch["turn"])
                    });
                match active {
                    Some(turn) if turn.state != crate::acp::AcpTurnState::Settled => (Working, None),
                    Some(turn) if turn.stop_reason == Some(crate::acp::schema::StopReason::EndTurn) => (Done, None),
                    Some(_) => (NeedsYou, Some("Bot turn stopped before the hand finished".into())),
                    None => (NeedsYou, Some("Bot turn evidence is unavailable. Check the work before handing it again.".into())),
                }
            }
        }
    } else {
        (
            NeedsYou,
            Some(
                "Dispatch was not confirmed. Check the worker's work before handing it again."
                    .into(),
            ),
        )
    };
    receipt.state = status;
    if let Some(reason) = reason {
        receipt.source_object["error"] = serde_json::json!(reason);
    } else if let Some(source) = receipt.source_object.as_object_mut() {
        source.remove("error");
    }
    Ok(receipt)
}

pub(super) fn receipts_in(
    conn: &Connection,
    state: &AppState,
) -> Result<Vec<work::Request>, BotError> {
    let mut query = conn.prepare("SELECT id FROM bot_requests WHERE json_type(source_json,'$.handPath')='text' ORDER BY id DESC").map_err(store_error)?;
    let ids = query
        .query_map([], |row| row.get::<_, i64>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(store_error)?;
    ids.into_iter()
        .map(|id| project_receipt(conn, state, work::read_request(conn, &format!("R-{id}"))?))
        .collect()
}

fn receipts(
    state: &AppState,
    path: &str,
) -> Result<std::collections::BTreeMap<String, work::Request>, BotError> {
    let conn = connect(&db_path())?;
    let mut receipts = std::collections::BTreeMap::new();
    for receipt in receipts_in(&conn, state)? {
        if receipt.source_object["handPath"] == path
            && let Some(branch) = receipt.source_object["branch"].as_str()
        {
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
        Command::Trail { receipt } => {
            let state = Arc::clone(state);
            tokio::task::spawn_blocking(move || {
                serde_json::to_value(trail_at(&db_path(), &state, &receipt)?).map_err(store_error)
            })
            .await
            .map_err(store_error)?
        }
        Command::RecordAnswer {
            receipt,
            attempt,
            question,
            answerer,
            text,
            routed_to_user,
        } => {
            let receipt = handoff_attempts::answer_at(
                &db_path(),
                &receipt,
                &attempt,
                &question,
                handoff_attempts::Answer {
                    answerer,
                    text,
                    answered_ms: crate::db::retention::now_ms(),
                    routed_to_user,
                },
            )?;
            crate::boss_attention::changed(state);
            let receipt = project_receipt(&connect(&db_path())?, state, receipt)?;
            serde_json::to_value(receipt).map_err(store_error)
        }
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
            let worker_session = uuid::Uuid::new_v4().to_string();
            let attempt = handoff_attempts::Attempt::new(worker_session.clone());
            let mut source_object = serde_json::json!({"handPath":project,"cwd":path,"branch":branch,"workItem":reference,"target":target,"engagementNote":engagement_note});
            source_object["launch"] = serde_json::json!(attempt.id);
            if bot_target.is_none() {
                source_object["attempt"] = serde_json::to_value(&attempt).map_err(store_error)?;
            }
            state.bots.launching.insert(attempt.id.clone());
            let _launch = LaunchGuard {
                launching: &state.bots.launching,
                id: attempt.id.clone(),
            };
            let receipt = work::execute_at(
                &db_path(),
                work::Command::Create {
                    bot_id: owner.id.clone(),
                    text,
                    source_object,
                },
            )?;
            if bot_target.is_none() {
                tracing::info!(source = "bots", receipt = %receipt.reference.id, attempt = %attempt.id, "Hand attempt persisted; dispatch not yet recorded");
            }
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
                    let mut request=crate::launch_service::spawn::SpawnRequest::new(crate::launch_service::spawn::SpawnOrigin::Managed, "Work on the referenced item.".into());
                    request.handoff=handoff;request.agent_type=Some(target.trim_start_matches("agent:").into());request.cwd=Some(path.clone());
                    let parent=owner.id.clone();let state=state.clone();let session=worker_session;
                    let child=tokio::task::spawn_blocking(move||crate::launch_service::spawn::spawn_with_identity(&state,crate::launch_service::Authority::Internal,&request,None,None,Some((&session,Some(&parent))))).await.map_err(|error|error.to_string())?.map_err(|error|error.to_string())?;
                    Ok(serde_json::json!({"kind":"agent","session":child.session_id,"task":child.task_id}))
                }
            }.await;
            let dispatched = record_dispatch_at(&db_path(), receipt, result);
            let receipt = project_receipt(&connect(&db_path())?, state, dispatched?)?;
            crate::boss_attention::changed(state);
            serde_json::to_value(receipt).map_err(store_error)
        }
    }
}

#[cfg(test)]
mod tests;
