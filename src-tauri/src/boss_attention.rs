//! Read-only projection of the items that wait on the user (manual checks and
//! Fabbrica requests, shown in Plans and Stories and the activity bell) plus
//! agent health (shown in the Activity Dashboard). The story store retains all
//! decision authority.
use crate::stories::{Story, StoryStatus, StoryStore};
use crate::{AppState, agent_report::ReportState, mcp_http::types::SessionInfo};
use serde::{Deserialize, Serialize};

#[cfg(test)]
#[path = "bots_attention_tests.rs"]
mod bots_tests;
#[cfg(test)]
#[path = "boss_attention_tests.rs"]
mod tests;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoryContext {
    pub id: String,
    pub title: String,
    pub status: StoryStatus,
}

impl From<&Story> for StoryContext {
    fn from(story: &Story) -> Self {
        Self {
            id: story.id.clone(),
            title: story.title.clone(),
            status: story.status,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(crate) struct OptionLabel {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttentionKind {
    ManualCheck,
    Bot,
    AcpPermission,
    AcpQuestion,
    Workflow,
    TriggerError,
    LostWorker,
    QuestionTicket,
    /// A Fabbrica help request (elicitation); see `fabbrica_attention.rs`.
    Help,
    /// A Fabbrica permission question.
    Approval,
    /// A Fabbrica outside request in the ask state (a stranger asked for work).
    OutsideRequest,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttentionItem {
    pub id: String,
    pub kind: AttentionKind,
    pub title: String,
    pub detail: String,
    pub options: Vec<OptionLabel>,
    pub project: String,
    pub connection_id: Option<String>,
    /// Plan that holds the story; the link target in Plans and Stories.
    pub plan_id: Option<String>,
    pub story: Option<StoryContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<AttentionTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<BotAttribution>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotAttribution {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum AttentionTarget {
    Question {
        ticket: crate::bots::questions::Question,
    },
    Acp {
        connection_id: crate::acp::AcpConnectionId,
        session_id: String,
        request_id: crate::acp::AcpHostRequestId,
    },
    Workflow {
        run_id: String,
    },
    Automation {
        automation_id: String,
        run_id: String,
        last_success_ms: Option<i64>,
    },
}

/// The two transports call this service; SQLite stays off the async executor,
/// while ACP questions are read from their live owner, not a mounted view.
pub(crate) async fn load(
    state: std::sync::Arc<AppState>,
    local_only: bool,
) -> Result<BossAttention, String> {
    let reader = state.clone();
    let (mut result, bots) = tokio::task::spawn_blocking(move || {
        let mut result = snapshot(&reader, local_only);
        let bots = match crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false) {
            Ok(bots) => bots,
            Err(error) => {
                result
                    .warnings
                    .push(format!("Bot attribution unavailable: {error:?}"));
                Vec::new()
            }
        };
        match crate::bots::sidebar::rows_at(
            &crate::db::path(crate::db::TUIC_DB),
            &reader.acp.chat_snapshots(),
            &bots,
            crate::bots::sidebar::workers(&reader),
        ) {
            Ok(rows) => result.bots = rows,
            Err(error) => result
                .warnings
                .push(format!("Bot rows unavailable: {error:?}")),
        }
        (result, bots)
    })
    .await
    .map_err(|error| error.to_string())?;
    for connection in state.acp.chat_snapshots() {
        match state
            .acp
            .pending_interactions(connection.connection_id)
            .await
        {
            Ok(interactions) => {
                result
                    .items
                    .extend(acp_items(&connection, interactions, &bots));
            }
            Err(error) => result
                .warnings
                .push(format!("Conversation attention unavailable: {error:?}")),
        }
    }
    for row in &mut result.bots {
        row.needs_you = result
            .items
            .iter()
            .filter(|item| item.bot.as_ref().is_some_and(|bot| bot.id == row.id))
            .count()
            + row
                .children
                .iter()
                .filter(|child| {
                    matches!(child.status, "waiting" | "error")
                        && state.session_maps.sessions.contains_key(&child.id)
                })
                .count();
    }
    result.items.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

fn acp_items(
    connection: &crate::acp::AcpConnectionSnapshot,
    interactions: Vec<crate::acp::AcpPendingInteraction>,
    bots: &[crate::bots::Bot],
) -> Vec<AttentionItem> {
    let mut items = Vec::new();
    for interaction in interactions {
        let session = interaction.session_id().to_string();
        let attachment = connection
            .attachments
            .iter()
            .find(|a| a.session_id.to_string() == session);
        let bot = bots
            .iter()
            .find(|b| b.definition.current_session_binding.as_deref() == Some(session.as_str()));
        let (kind, title, detail, options) = match &interaction {
            crate::acp::AcpPendingInteraction::Permission { request, .. } => (
                AttentionKind::AcpPermission,
                request.title.clone(),
                "Native permission request".to_owned(),
                request
                    .options
                    .iter()
                    .map(|option| OptionLabel {
                        id: option.option_id.to_string(),
                        label: option.name.clone(),
                    })
                    .collect(),
            ),
            crate::acp::AcpPendingInteraction::Elicitation { request, .. } => (
                AttentionKind::AcpQuestion,
                request.message.clone(),
                "Conversation question".to_owned(),
                Vec::new(),
            ),
        };
        let request_id = interaction.request_id();
        let identity =
            serde_json::to_value(request_id).expect("ACP request IDs serialize as UUIDs");
        items.push(AttentionItem {
            id: format!("acp:{}", identity.as_str().unwrap_or_default()),
            kind,
            title: bot.map_or_else(
                || title.clone(),
                |bot| format!("{} › {title}", bot.definition.name),
            ),
            detail,
            options,
            project: attachment
                .map(|a| a.cwd.to_string_lossy().into_owned())
                .unwrap_or_default(),
            connection_id: None,
            plan_id: None,
            story: None,
            target: Some(AttentionTarget::Acp {
                connection_id: connection.connection_id,
                session_id: session,
                request_id,
            }),
            bot: bot.map(|b| BotAttribution {
                id: b.id.clone(),
                name: b.definition.name.clone(),
            }),
        });
    }
    items
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentHealth {
    pub session_id: String,
    pub connection_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub reason: String,
}

#[derive(Default, Debug, Serialize)]
pub(crate) struct BossAttention {
    pub bots: Vec<crate::bots::sidebar::Row>,
    pub resolved: Vec<AttentionItem>,
    pub items: Vec<AttentionItem>,
    pub health: Vec<AgentHealth>,
    pub warnings: Vec<String>,
    pub fabbrica: crate::fabbrica_attention::FabbricaView,
}

/// Project a complete fresh snapshot; never retain decided items in this view.
pub(crate) fn snapshot(state: &AppState, local_only: bool) -> BossAttention {
    let rows = crate::mcp_http::session::session_rows_including_remote(state);
    let projects = crate::config::local_repository_paths();
    let mut result = BossAttention::default();
    match crate::bots::questions::projection_at(&crate::db::path(crate::db::TUIC_DB)) {
        Ok((pending, resolved)) => {
            result.items.extend(pending);
            result.resolved = resolved;
        }
        Err(error) => result
            .warnings
            .push(format!("Question tickets unavailable: {error:?}")),
    }
    match StoryStore::open() {
        Ok(stories) => {
            for project in projects {
                if let Err(error) = add_project(&mut result, &stories, &project) {
                    result.warnings.push(format!("{project}: {error}"));
                }
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Story state unavailable: {error}")),
    }
    if !local_only {
        crate::remote_mirror::add_manual_checks(state, &mut result);
    }
    match crate::bots::runtime::refusals_at(&crate::db::path(crate::db::TUIC_DB)) {
        Ok(refusals) => {
            for (id, name, reason) in refusals {
                result.items.push(AttentionItem {
                    id: format!("bot:{id}"),
                    kind: AttentionKind::Bot,
                    title: format!("{name} › Needs you"),
                    detail: reason,
                    options: vec![],
                    project: String::new(),
                    connection_id: None,
                    plan_id: None,
                    story: None,
                    target: None,
                    bot: Some(BotAttribution {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                });
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Bot state unavailable: {error:?}")),
    }
    match crate::workflows::RunStore::open().and_then(|store| store.attention_items()) {
        Ok(items) => result.items.extend(items),
        Err(error) => result
            .warnings
            .push(format!("Workflow attention unavailable: {error}")),
    }
    match crate::automations::store::RunStore::open().and_then(|store| store.attention_failures()) {
        Ok(failures) => {
            for (run, last_success_ms) in failures {
                // Native questions already have their exact source-owned row.
                if run.status == crate::automations::run::RunStatus::NeedsYou
                    && !run.definition.target.is_agent()
                {
                    continue;
                }
                let bot = match &run.definition.target {
                    crate::automations::model::AutomationTarget::Bot { id } => {
                        crate::bots::get_at(&crate::db::path(crate::db::TUIC_DB), id)
                            .ok()
                            .map(|bot| BotAttribution {
                                id: bot.id,
                                name: bot.definition.name,
                            })
                    }
                    _ => None,
                };

                result.items.push(AttentionItem {
                    id: format!("automation:{}", run.definition.id),
                    kind: AttentionKind::TriggerError,
                    title: format!(
                        "{}{} › Trigger failed",
                        bot.as_ref()
                            .map(|bot| format!("{} › ", bot.name))
                            .unwrap_or_default(),
                        run.definition.name
                    ),
                    detail: run.reason.unwrap_or_else(|| format!("{:?}", run.status)),
                    options: vec![OptionLabel {
                        id: "retry".into(),
                        label: "Retry".into(),
                    }],
                    project: run.definition.repository,
                    connection_id: None,
                    plan_id: None,
                    story: None,
                    bot,
                    target: Some(AttentionTarget::Automation {
                        automation_id: run.definition.id,
                        run_id: run.id,
                        last_success_ms,
                    }),
                });
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Trigger attention unavailable: {error}")),
    }
    add_health(&mut result, rows);
    crate::fabbrica_attention::add_to(&mut result, state);
    result.items.sort_by(|a, b| a.id.cmp(&b.id));
    result
        .health
        .sort_by(|a, b| (&a.connection_id, &a.session_id).cmp(&(&b.connection_id, &b.session_id)));
    result
}

pub(crate) fn add_project(
    result: &mut BossAttention,
    stories: &StoryStore,
    project: &str,
) -> Result<(), String> {
    for plan in stories.list_plans(project)? {
        for story in stories
            .list_stories(&plan.id)?
            .into_iter()
            .filter(|s| !s.archived)
        {
            let context = StoryContext::from(&story);
            if story.status == StoryStatus::Qa {
                result.items.push(AttentionItem {
                    id: format!("story:{}", story.id),
                    kind: AttentionKind::ManualCheck,
                    title: story.title.clone(),
                    detail: "Manual checks are waiting.".into(),
                    options: vec![],
                    project: project.into(),
                    connection_id: None,
                    plan_id: Some(story.plan_id.clone()),
                    story: Some(context),
                    target: None,
                    bot: None,
                });
            }
        }
    }
    Ok(())
}

/// Agent health only. A terminal question is activity, not a waiting item: the
/// dashboard row and the awaiting-input badge already report it.
pub(crate) fn add_health(result: &mut BossAttention, rows: Vec<SessionInfo>) {
    for row in rows {
        let stage = row.agent_report.stage.as_deref();
        let report = row.agent_report.report.as_ref();
        let state = row.state.as_ref();
        let name = row
            .display_name
            .as_deref()
            .or(row.alias.as_deref())
            .unwrap_or(&row.session_id)
            .to_owned();
        let health = if report.is_some_and(|r| r.state == ReportState::Failed) {
            Some(("Failed", "The agent reported a failure.".into()))
        } else if row.agent_report.stalled {
            Some(("Stalled", "The owning host flagged no report, input or output within its configured silence window.".into()))
        } else if let Some(error) = state.and_then(|s| s.last_error.as_ref()) {
            Some(("Failed", error.clone()))
        } else if stage == Some("undelivered_input") {
            Some((
                "Input stalled",
                "Input is pending, failed or delivery is uncertain.".into(),
            ))
        } else if stage == Some("blocked") {
            Some((
                "Blocked",
                "The agent is waiting for a dependency or recovery.".into(),
            ))
        } else {
            None
        };
        if let Some((kind, reason)) = health {
            result.health.push(AgentHealth {
                session_id: row.session_id,
                connection_id: row.connection_id,
                name,
                kind: kind.into(),
                reason,
            });
        }
    }
}

/// Typed report publication wakes both desktop and browser readers without forwarding prose.
pub(crate) fn changed(state: &AppState) {
    let _ = state
        .event_bus
        .send(crate::state::AppEvent::BossAttentionChanged);
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit("boss-attention-changed", serde_json::json!({}));
    }
}
