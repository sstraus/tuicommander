//! Read-only bot workspace projection. Counts and attribution stay in the backend.
use super::*;
use crate::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Workspace {
    bot: Bot,
    settings_state: runtime::SettingsState,
    crew: Vec<CrewMember>,
    trigger_health: &'static str,
    problem: Option<problem::Problem>,
    context: String,
    context_percent: Option<u64>,
    status: &'static str,
    workflow_runs: Vec<serde_json::Value>,
    gates: Vec<serde_json::Value>,
    pending_hands: Vec<work::Request>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CrewMember {
    id: String,
    name: String,
    state: String,
    intent: Option<String>,
    work_item: Option<String>,
    lost: bool,
}

pub(crate) fn project(state: &AppState, bot: Bot) -> Result<Workspace, BotError> {
    let settings_state = runtime::settings_state(state, &bot)?;
    let projected = sidebar::rows(state, std::slice::from_ref(&bot))?;
    let children = &projected[0].children;
    let mut crew = Vec::new();
    for row in &state.session_maps.session_states {
        if !row
            .engagement_contract
            .as_ref()
            .is_some_and(|binding| binding.worker && binding.bot_id == bot.id)
        {
            continue;
        }
        let session = state.session_maps.sessions.get(row.key());
        let acp = state.acp.peer_snapshot(row.key());
        let live = session.is_some()
            || acp
                .as_ref()
                .is_some_and(|snapshot| snapshot.settlement.is_none());
        let status = row.agent_state.as_deref().unwrap_or("idle");
        let lost = !live && !matches!(status, "completed" | "stopped");
        let child = children.iter().find(|child| &child.id == row.key());
        let name = child
            .map(|child| child.name.clone())
            .unwrap_or_else(|| row.key().clone());
        let work_item = child
            .and_then(|child| child.reference.as_ref())
            .map(|reference| reference.id.clone());
        let status = child.map(|child| child.status).unwrap_or(status);
        crew.push(CrewMember {
            id: row.key().clone(),
            name,
            state: status.into(),
            intent: row.agent_intent.clone(),
            work_item,
            lost,
        });
    }
    crew.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let mut sessions: Vec<String> = crew.iter().map(|member| member.id.clone()).collect();
    sessions.push(bot.id.clone());
    sessions.extend(bot.previous_bindings.iter().cloned());
    sessions.extend(bot.definition.current_session_binding.iter().cloned());
    let store = crate::workflows::RunStore::open().map_err(store_error)?;
    let workflow_runs = store.bot_run_summaries(&sessions).map_err(store_error)?;
    let gates = store
        .bot_gate_receipts(&workflow_runs)
        .map_err(store_error)?;
    let snapshots = state.acp.chat_snapshots();
    let context_usage = snapshots
        .iter()
        .flat_map(|connection| &connection.attachments)
        .find(|attachment| {
            bot.definition.current_session_binding.as_deref()
                == Some(attachment.session_id.to_string().as_str())
        })
        .and_then(|attachment| attachment.usage.as_ref())
        .and_then(|usage| usage.context.as_ref());
    let context_percent = context_usage
        .filter(|usage| usage.size > 0)
        .map(|usage| usage.used.saturating_mul(100) / usage.size);
    let context = context_usage
        .map(|usage| format!("{} / {} tokens", usage.used, usage.size))
        .unwrap_or_else(|| "Not reported".into());
    let trigger_health = if bot.definition.triggers_paused {
        "Paused"
    } else {
        "Enabled"
    };
    let problem = problem::current(state, &crate::db::path(crate::db::TUIC_DB), &bot)?;
    let conn = connect(&crate::db::path(crate::db::TUIC_DB))?;
    let mut pending_hands = Vec::new();
    for receipt in handoffs::receipts_in(&conn, state)? {
        if receipt.bot_id == bot.id && receipt.state != work::RequestState::Done {
            pending_hands.push(receipt);
        }
    }
    Ok(Workspace {
        bot,
        settings_state,
        crew,
        trigger_health,
        problem,
        context_percent,
        status: projected[0].status,
        context,
        workflow_runs,
        gates,
        pending_hands,
    })
}
