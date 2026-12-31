//! Sidebar display data, projected with the same attention snapshot on both transports.
use super::*;
use crate::acp::{AcpChatActivityState, AcpConnectionState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    pub shortcut_index: u8,
    pub status: &'static str,
    pub detail: Option<String>,
    pub needs_you: usize,
    pub children: Vec<Child>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Child {
    pub id: String,
    pub name: String,
    pub reference: Option<work::WorkItemRef>,
    pub status: &'static str,
}
pub(crate) struct Worker {
    pub bot_id: String,
    pub peer: String,
    pub child: Child,
}

/// Only live, contracted workers belong under a bot; a broken transient parent edge does not orphan them.
pub(crate) fn workers(state: &crate::AppState) -> Vec<Worker> {
    let sessions = crate::mcp_http::session::session_rows_including_remote(state);
    let states: Vec<_> = state
        .session_maps
        .session_states
        .iter()
        .map(|entry| (entry.key().clone(), entry.value().clone()))
        .collect();
    states
        .into_iter()
        .filter_map(|(id, session)| {
            let binding = session
                .engagement_contract
                .as_ref()
                .filter(|binding| binding.worker)?;
            let row = sessions.iter().find(|row| row.session_id == id);
            let acp = state
                .acp
                .peer_snapshot(&id)
                .filter(|snapshot| snapshot.settlement.is_none());
            let status = if let Some(snapshot) = acp {
                match snapshot
                    .attachments
                    .iter()
                    .find(|attachment| {
                        !matches!(
                            attachment.state,
                            crate::acp::AcpAttachmentState::Closed
                                | crate::acp::AcpAttachmentState::Detached
                        )
                    })?
                    .activity
                    .state
                {
                    AcpChatActivityState::Busy => "working",
                    AcpChatActivityState::Awaiting => "waiting",
                    AcpChatActivityState::Idle => "idle",
                }
            } else {
                let row = row?;
                match row.state.as_ref()?.activity {
                    crate::state::SessionActivity::Busy
                    | crate::state::SessionActivity::Background => "working",
                    crate::state::SessionActivity::Question => "waiting",
                    crate::state::SessionActivity::Error
                    | crate::state::SessionActivity::Stalled => "error",
                    _ => "idle",
                }
            };
            let peer = row
                .and_then(|row| row.tuic_session.clone())
                .unwrap_or_else(|| id.clone());
            let name = row
                .and_then(|row| row.display_name.clone().or_else(|| row.alias.clone()))
                .or_else(|| state.peer_agents.get(&peer).map(|peer| peer.name.clone()))
                .unwrap_or_else(|| id.clone());
            Some(Worker {
                bot_id: binding.bot_id.clone(),
                peer: peer.clone(),
                child: Child {
                    id,
                    name,
                    reference: state.agent_reports.work_item(state, &peer),
                    status,
                },
            })
        })
        .collect()
}

const UNAVAILABLE: &str = "Bot session is unavailable; resume has not succeeded";

/// The rows with the live state of every program. The conversation of a program that starts
/// is not bound to its bot yet, so its open question is read by the id of the bot.
pub(crate) fn rows(state: &crate::AppState, bots: &[Bot]) -> Result<Vec<Row>, BotError> {
    let mut rows = rows_at(
        &crate::db::path(crate::db::TUIC_DB),
        &state.acp.chat_snapshots(),
        bots,
        workers(state),
    )?;
    for row in &mut rows {
        // A resume shows the same state as the first start of a bot, and so does a quit of
        // TUIC, which ends the process before the window closes.
        if row.detail.as_deref() == Some(UNAVAILABLE)
            && (state.acp.is_quitting() || state.bots.start_is_due(&row.id))
        {
            row.status = "idle";
            row.detail = None;
        }
        let stands_still = row.status == "idle" || row.detail.as_deref() == Some(UNAVAILABLE);
        if stands_still && start_waits_for_the_user(state, &row.id) {
            row.status = "waiting";
            row.detail = None;
        }
    }
    Ok(rows)
}

fn start_waits_for_the_user(state: &crate::AppState, bot_id: &str) -> bool {
    state.acp.peer_snapshot(bot_id).is_some_and(|program| {
        program.settlement.is_none()
            && program.attachments.iter().any(|attachment| {
                !attachment.pending_elicitation_ids.is_empty()
                    || !attachment.pending_permission_ids.is_empty()
            })
    })
}

pub(crate) fn rows_at(
    path: &Path,
    snapshots: &[crate::acp::AcpConnectionSnapshot],
    bots: &[Bot],
    workers: Vec<Worker>,
) -> Result<Vec<Row>, BotError> {
    let conn = connect(path)?;
    let mut children = std::collections::BTreeMap::<String, Vec<Child>>::new();
    for mut worker in workers {
        let mut statement = conn.prepare("SELECT id FROM stories WHERE claim_session IN (?1,?2) UNION SELECT story_id FROM external_story_execution WHERE claim_session IN (?1,?2)").map_err(store_error)?;
        let claims = statement
            .query_map(params![worker.child.id, worker.peer], |row| {
                row.get::<_, String>(0)
            })
            .map_err(store_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(store_error)?;
        if let [id] = claims.as_slice() {
            worker.child.reference = Some(work::WorkItemRef {
                source: work::Source::Story,
                id: id.clone(),
            });
        }
        children
            .entry(worker.bot_id)
            .or_default()
            .push(worker.child);
    }
    let mut rows = Vec::new();
    for bot in bots {
        let live = snapshots.iter().find_map(|connection| {
            connection
                .attachments
                .iter()
                .find(|attachment| {
                    bot.definition.current_session_binding.as_deref()
                        == Some(attachment.session_id.to_string().as_str())
                })
                .map(|attachment| (connection, attachment))
        });
        // Admission also refuses intentionally paused triggers; only retained failures
        // make the sidebar row an error.
        let (refusal, fault): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT refusal, fault FROM bot_runtime WHERE bot_id=?1",
                [&bot.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(store_error)?
            .unwrap_or_default();
        // A refused program change stays in "Needs you", but the previous program works.
        let refusal = match refusal {
            Some(reason) if history::turn_since_refusal(&conn, &bot.id, &reason, true)? => None,
            refusal => refusal,
        };
        let (status, detail) = if let Some(reason) = refusal.or(fault) {
            ("error", Some(reason))
        } else if live.is_some_and(|(connection, _)| connection.state == AcpConnectionState::Failed)
        {
            ("error", Some("Bot connection failed".to_owned()))
        } else if live
            .is_some_and(|(_, attachment)| attachment.activity.state == AcpChatActivityState::Busy)
        {
            ("working", Some("Processing work".to_owned()))
        } else if live.is_some_and(|(_, attachment)| {
            attachment.activity.state == AcpChatActivityState::Awaiting
        }) {
            ("waiting", None)
        } else if bot.definition.triggers_paused {
            ("paused", None)
        } else if bot.definition.current_session_binding.is_some()
            && live.is_none_or(|(connection, _)| connection.settlement.is_some())
        {
            ("error", Some(UNAVAILABLE.to_owned()))
        } else {
            ("idle", None)
        };
        let mut children = children.remove(&bot.id).unwrap_or_default();
        children.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        rows.push(Row {
            id: bot.id.clone(),
            name: bot.definition.name.clone(),
            shortcut_index: match bot.definition.bot_type {
                BotType::Orchestrator => 1,
                BotType::Architect => 2,
            },
            status,
            detail,
            needs_you: 0,
            children,
        });
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: workers lose their source/id, remain attached to a released claim, or appear under the wrong bot.
    #[test]
    fn sidebar_workers_keep_current_source_and_follow_story_claims() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = root.path().join("tuic.sqlite3");
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        let workers = || {
            [work::Source::Issue, work::Source::Pr, work::Source::Request]
                .into_iter()
                .enumerate()
                .map(|(index, source)| Worker {
                    bot_id: bot.id.clone(),
                    peer: format!("peer-{index}"),
                    child: Child {
                        id: format!("worker-{index}"),
                        name: format!("Worker {index}"),
                        status: "working",
                        reference: Some(work::WorkItemRef {
                            source,
                            id: format!("item-{index}"),
                        }),
                    },
                })
                .collect()
        };
        let rows = rows_at(&path, &[], std::slice::from_ref(&bot), workers()).unwrap();
        assert_eq!(
            serde_json::to_value(rows).unwrap(),
            serde_json::json!([{
                "id":bot.id, "name":"orchestrator", "shortcutIndex":1, "status":"paused", "detail":null, "needsYou":0,
                "children":[
                    {"id":"worker-0","name":"Worker 0","status":"working","reference":{"source":"issue","id":"item-0"}},
                    {"id":"worker-1","name":"Worker 1","status":"working","reference":{"source":"pr","id":"item-1"}},
                    {"id":"worker-2","name":"Worker 2","status":"working","reference":{"source":"request","id":"item-2"}}
                ]
            }])
        );
        let conn = connect(&path).unwrap();
        conn.execute("INSERT INTO external_story_execution(adapter_id,story_id,claim_session) VALUES('adapter','story-1','peer-0')", []).unwrap();
        let rows = rows_at(&path, &[], std::slice::from_ref(&bot), workers()).unwrap();
        assert_eq!(
            serde_json::to_value(rows).unwrap()[0]["children"][0]["reference"],
            serde_json::json!({"source":"story","id":"story-1"})
        );
        conn.execute("UPDATE external_story_execution SET claim_session=NULL", [])
            .unwrap();
        let rows = rows_at(&path, &[], std::slice::from_ref(&bot), workers()).unwrap();
        assert_eq!(
            serde_json::to_value(rows).unwrap()[0]["children"][0]["reference"],
            serde_json::json!({"source":"issue","id":"item-0"})
        );
        let mut architect =
            create_at(&path, super::super::tests::input(BotType::Architect), 2).unwrap();
        architect.definition.name = "Renamed bot".into();
        let rows = rows_at(&path, &[], &[architect], vec![]).unwrap();
        assert_eq!(
            serde_json::to_value(rows).unwrap()[0]["shortcutIndex"],
            serde_json::json!(2)
        );
        let report = crate::agent_report::parse(&serde_json::json!({"message":"Working","report":{"state":"progress","work_item":{"source":"pr","id":"P-17"}}})).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(report).unwrap()["work_item"],
            serde_json::json!({"source":"pr","id":"P-17"})
        );
    }

    // Catches: a bound, unpaused bot whose session is missing or whose connection
    // settled being shown as healthy idle, or the error leaking onto unbound,
    // paused or live bots.
    #[test]
    fn sidebar_marks_bound_bot_without_usable_connection_as_error() {
        use crate::acp::{
            AcpConnectionId, AcpConnectionSettlement, AcpConnectionSettlementReason,
            AcpConnectionSnapshot,
        };
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = root.path().join("tuic.sqlite3");
        let mut bound = super::super::tests::input(BotType::Orchestrator);
        bound.triggers_paused = false;
        let bound = create_at(&path, bound, 1).unwrap();
        let mut unbound = super::super::tests::input(BotType::Architect);
        unbound.triggers_paused = false;
        unbound.current_session_binding = None;
        let unbound = create_at(&path, unbound, 2).unwrap();
        let bots = [bound, unbound];
        let connection = |settlement: Option<AcpConnectionSettlementReason>| {
            let connection_id = AcpConnectionId::new();
            AcpConnectionSnapshot {
                contract_version: None,
                connection_id,
                generation: 1,
                state: AcpConnectionState::Ready,
                agent_info: None,
                capabilities: None,
                attachments: vec![
                    serde_json::from_value(serde_json::json!({
                        "sessionId":"session-1", "state":"idle", "cwd":"/notes",
                        "additionalDirectories":[], "configOptions":[], "usage":null,
                        "activeTurn":null, "pendingPermissionIds":[], "pendingElicitationIds":[]
                    }))
                    .unwrap(),
                ],
                earliest_sequence: 1,
                latest_sequence: 0,
                settlement: settlement.map(|reason| AcpConnectionSettlement {
                    connection_id,
                    generation: 1,
                    reason,
                }),
            }
        };
        let statuses = |snapshots: &[AcpConnectionSnapshot]| {
            serde_json::to_value(rows_at(&path, snapshots, &bots, Vec::new()).unwrap())
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["name"].clone(),
                        row["status"].clone(),
                        row["detail"].clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let unavailable = (
            serde_json::json!("orchestrator"),
            serde_json::json!("error"),
            serde_json::json!("Bot session is unavailable; resume has not succeeded"),
        );
        let unbound_idle = (
            serde_json::json!("architect"),
            serde_json::json!("idle"),
            serde_json::Value::Null,
        );
        assert_eq!(
            statuses(&[]),
            vec![unbound_idle.clone(), unavailable.clone()]
        );
        assert_eq!(
            statuses(&[connection(Some(AcpConnectionSettlementReason::Eof))]),
            vec![unbound_idle.clone(), unavailable]
        );
        assert_eq!(
            statuses(&[connection(None)]),
            vec![
                unbound_idle.clone(),
                (
                    serde_json::json!("orchestrator"),
                    serde_json::json!("idle"),
                    serde_json::Value::Null
                )
            ]
        );
        let mut paused = bots[0].clone();
        paused.definition.triggers_paused = true;
        assert_eq!(
            serde_json::to_value(rows_at(&path, &[], &[paused], Vec::new()).unwrap()).unwrap()[0]["status"],
            "paused"
        );
    }
}
