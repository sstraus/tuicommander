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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttentionKind {
    #[default]
    ManualCheck,
    Bot,
    AcpPermission,
    AcpQuestion,
    Workflow,
    /// An automation that failed before its agent, bot turn or workflow was launched.
    TriggerError,
    /// A launched automation run that failed.
    RunFailed,
    /// A launched automation run that reached its maximum duration.
    RunTimedOut,
    LostWorker,
    /// A story delivery that ended blocked. It asks nothing.
    DeliveryBlocked,
    QuestionTicket,
    TerminalQuestion,
    ProgressQuestion,
    /// A Fabbrica help request (elicitation); see `fabbrica_attention.rs`.
    Help,
    /// A Fabbrica permission question.
    Approval,
    /// A Fabbrica outside request in the ask state (a stranger asked for work).
    OutsideRequest,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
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
    /// When the source saved the notice, for an item whose target has no time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<i64>,
    /// The program of this bot is not installed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_installed: bool,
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
    Progress {
        entry_id: i64,
        since_ms: u64,
    },
    Terminal {
        session_id: String,
        entry_id: Option<i64>,
        since_ms: u64,
        parented: bool,
    },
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
        started_ms: Option<i64>,
        /// When the run failed, timed out or began to wait. An older daemon omits it.
        #[serde(default)]
        since_ms: i64,
        last_success_ms: Option<i64>,
    },
}

/// The two transports call this service; SQLite stays off the async executor,
/// while ACP questions are read from their live owner, not a mounted view.
/// `local_only` is the read of a remote mirror: it uses only the manual checks,
/// and a released client rejects the whole reply for one kind that it does not know.
pub(crate) async fn load(
    state: std::sync::Arc<AppState>,
    local_only: bool,
) -> Result<BossAttention, String> {
    if local_only {
        return tokio::task::spawn_blocking(manual_checks)
            .await
            .map_err(|error| error.to_string());
    }
    let reader = state.clone();
    let (mut result, bots) = tokio::task::spawn_blocking(move || {
        let mut result = snapshot(&reader);
        let bots = match crate::bots::list_at(&crate::db::path(crate::db::TUIC_DB), false) {
            Ok(bots) => bots,
            Err(error) => {
                result
                    .warnings
                    .push(format!("Bot attribution unavailable: {error:?}"));
                Vec::new()
            }
        };
        match crate::bots::sidebar::rows(&reader, &bots) {
            Ok(rows) => result.bots = rows,
            Err(error) => result
                .warnings
                .push(format!("Bot rows unavailable: {error:?}")),
        }
        (result, bots)
    })
    .await
    .map_err(|error| error.to_string())?;
    add_acp_questions(&mut result, &state, &bots).await;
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

/// Notice reads exclude story scans, bot rows and automations. A source that
/// cannot be read is a warning and never silences the others.
pub(crate) async fn questions(state: std::sync::Arc<AppState>) -> Result<BossAttention, String> {
    let reader = state.clone();
    let mut result = tokio::task::spawn_blocking(move || {
        let mut result = BossAttention::default();
        match crate::bots::questions::projection_at(&crate::db::path(crate::db::TUIC_DB)) {
            Ok((pending, _)) => result.items.extend(pending),
            Err(error) => result.warnings.push(format!("{error:?}")),
        }
        add_questions(
            &mut result,
            &reader,
            &crate::mcp_http::session::session_rows_including_remote(&reader),
        );
        if let Err(error) =
            crate::workflows::RunStore::open().and_then(|store| store.add_questions(&mut result))
        {
            result.warnings.push(error);
        }
        crate::fabbrica_attention::add_to(&mut result, &reader);
        result
    })
    .await
    .map_err(|e| e.to_string())?;
    add_acp_questions(&mut result, &state, &[]).await;
    Ok(result)
}

async fn add_acp_questions(
    result: &mut BossAttention,
    state: &AppState,
    bots: &[crate::bots::Bot],
) {
    for connection in state.acp.chat_snapshots() {
        match state
            .acp
            .pending_interactions(connection.connection_id)
            .await
        {
            Ok(interactions) => {
                result
                    .items
                    .extend(acp_items(&connection, interactions, bots));
            }
            Err(error) => result
                .warnings
                .push(format!("Conversation attention unavailable: {error:?}")),
        }
    }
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
        let bound = |session: &str| {
            bots.iter()
                .find(|b| b.definition.current_session_binding.as_deref() == Some(session))
        };
        // Another session of a bot's process is a fork of its conversation.
        let bot = bound(&session).or_else(|| {
            connection
                .attachments
                .iter()
                .find_map(|a| bound(&a.session_id.to_string()))
        });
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
            target: Some(AttentionTarget::Acp {
                connection_id: connection.connection_id,
                session_id: session,
                request_id,
            }),
            bot: bot.map(|b| BotAttribution {
                id: b.id.clone(),
                name: b.definition.name.clone(),
            }),
            ..Default::default()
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

impl BossAttention {
    /// An interrupted run of a bot joins the bot's unread interruption notice,
    /// so one quit gives one item. Only interrupted runs carry a bot.
    pub(crate) fn add_runs(&mut self, runs: Vec<AttentionItem>) {
        for run in runs {
            let notice = run.bot.as_ref().and_then(|bot| {
                let prefix = format!("bot:{}:interrupted:", bot.id);
                // The notices of a bot are in the order in which they were saved.
                self.items
                    .iter_mut()
                    .rfind(|item| item.id.starts_with(&prefix))
            });
            match notice {
                Some(notice) => notice.detail = format!("{} {}", notice.detail, run.detail),
                None => self.items.push(run),
            }
        }
    }
}

/// The manual checks of the projects on this machine.
fn manual_checks() -> BossAttention {
    let mut result = BossAttention::default();
    match StoryStore::open() {
        Ok(stories) => {
            for project in crate::config::local_repository_paths() {
                if let Err(error) = add_project(&mut result, &stories, &project) {
                    result.warnings.push(format!("{project}: {error}"));
                }
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Story state unavailable: {error}")),
    }
    result.items.sort_by(|a, b| a.id.cmp(&b.id));
    result
}

/// Project a complete fresh snapshot; never retain decided items in this view.
pub(crate) fn snapshot(state: &AppState) -> BossAttention {
    let rows = crate::mcp_http::session::session_rows_including_remote(state);
    let mut result = manual_checks();
    match crate::bots::questions::projection_at(&crate::db::path(crate::db::TUIC_DB)) {
        Ok((pending, resolved)) => {
            result.items.extend(pending);
            result.resolved = resolved;
        }
        Err(error) => result
            .warnings
            .push(format!("Question tickets unavailable: {error:?}")),
    }
    crate::remote_mirror::add_manual_checks(state, &mut result);
    let bot_path = crate::db::path(crate::db::TUIC_DB);
    let bot_attention = crate::bots::runtime::refusals_at(&bot_path).and_then(|refusals| {
        let mut items: Vec<_> = refusals
            .into_iter()
            .map(|(id, name, reason)| (format!("bot:{id}"), id, name, reason, None))
            .collect();
        let interruptions = match crate::workflows::RunStore::open() {
            Ok(runs) => crate::bots::history::open_interruptions_at(&bot_path, &runs)?,
            // The workflow read below reports this error.
            Err(_) => crate::bots::history::interruptions_at(&bot_path)?,
        };
        items.extend(
            interruptions
                .into_iter()
                .map(|(key, id, name, reason, created)| (key, id, name, reason, Some(created))),
        );
        Ok(items)
    });
    match bot_attention {
        Ok(items) => {
            for (attention_id, id, name, reason, since_ms) in items {
                // An unreadable bot has already failed the read of the refusals.
                let not_installed = crate::bots::get_at(&bot_path, &id).is_ok_and(|bot| {
                    crate::bots::problem::missing_program(state, &bot, &reason).is_some()
                });
                result.items.push(AttentionItem {
                    id: attention_id,
                    kind: AttentionKind::Bot,
                    title: format!("{name} › Needs you"),
                    detail: reason,
                    project: String::new(),
                    bot: Some(BotAttribution {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                    since_ms,
                    not_installed,
                    ..Default::default()
                });
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Bot state unavailable: {error:?}")),
    }
    match crate::workflows::RunStore::open().and_then(|store| store.attention_items()) {
        Ok(items) => result.add_runs(items),
        Err(error) => result
            .warnings
            .push(format!("Workflow attention unavailable: {error}")),
    }
    match crate::automations::definitions::DefinitionStore::new()
        .load()
        .and_then(|config| {
            crate::automations::store::RunStore::open()?.attention_failures(&config.definitions)
        }) {
        Ok(failures) => {
            for (run, last_success_ms) in failures {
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

                result
                    .items
                    .push(automation_item(run, last_success_ms, bot));
            }
        }
        Err(error) => result
            .warnings
            .push(format!("Trigger attention unavailable: {error}")),
    }
    add_questions(&mut result, state, &rows);
    if state.config.read().services.push.enabled && state.push_store.is_empty() {
        result.warnings.push("Push is enabled but no phone is registered. Open the phone app to restore its subscription.".into());
    }
    add_health(&mut result, rows);
    crate::fabbrica_attention::add_to(&mut result, state);
    result.items.sort_by(|a, b| a.id.cmp(&b.id));
    result
        .health
        .sort_by(|a, b| (&a.connection_id, &a.session_id).cmp(&(&b.connection_id, &b.session_id)));
    result
}

pub(crate) fn automation_item(
    run: crate::automations::run::AutomationRun,
    last_success_ms: Option<i64>,
    bot: Option<BotAttribution>,
) -> AttentionItem {
    use crate::automations::run::RunStatus;
    let (kind, outcome) = match run.status {
        _ if !run.launched() => (AttentionKind::TriggerError, "Trigger failed"),
        RunStatus::TimedOut => (AttentionKind::RunTimedOut, "Run timed out"),
        _ => (AttentionKind::RunFailed, "Run failed"),
    };
    AttentionItem {
        id: format!("automation:{}", run.definition.id),
        kind,
        title: format!(
            "{}{} › {outcome}",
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
        bot,
        target: Some(AttentionTarget::Automation {
            automation_id: run.definition.id,
            run_id: run.id,
            started_ms: run.started_ms,
            since_ms: run.finished_ms.unwrap_or(run.updated_ms),
            last_success_ms,
        }),
        ..Default::default()
    }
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
                    project: project.into(),
                    plan_id: Some(story.plan_id.clone()),
                    story: Some(context),
                    ..Default::default()
                });
            }
        }
    }
    Ok(())
}

fn add_questions(result: &mut BossAttention, state: &AppState, rows: &[SessionInfo]) {
    let questions =
        match crate::progress::ProgressStore::open().and_then(|store| store.open_questions()) {
            Ok(questions) => questions,
            Err(error) => {
                result.warnings.push(error);
                Vec::new()
            }
        };
    for (entry, author) in &questions {
        if entry.pty_id.is_none()
            && author
                .as_deref()
                .and_then(|author| state.acp.peer_conversation(author))
                .is_some()
        {
            result.items.push(AttentionItem {
                id: format!("progress:{}", entry.id),
                kind: AttentionKind::ProgressQuestion,
                title: entry.agent_name.clone().unwrap_or_else(|| "AI Chat".into()),
                detail: entry.text.clone(),
                project: entry.project.clone(),
                target: Some(AttentionTarget::Progress {
                    entry_id: entry.id,
                    since_ms: entry.created_at_ms,
                }),
                ..Default::default()
            });
        }
    }
    for row in rows {
        let Some(session) = row.state.as_ref() else {
            continue;
        };
        let name = row
            .display_name
            .as_deref()
            .or(row.alias.as_deref())
            .unwrap_or("Agent");
        let mut waits: Vec<_> = questions
            .iter()
            .filter(|(_, author)| {
                author.is_some() && author.as_deref() == row.tuic_session.as_deref()
            })
            .map(|(entry, _)| {
                (
                    format!("progress:{}", entry.id),
                    AttentionKind::ProgressQuestion,
                    entry.text.clone(),
                    Some(entry.id),
                    entry.created_at_ms,
                )
            })
            .collect();
        // The journal owns a yes/no question; its terminal evidence is not a second source.
        // A plain blocked report has only the declared question of its session.
        let declared = session.declared_question.as_ref().filter(|_| {
            !crate::progress::ProgressStore::open()
                .and_then(|store| store.last_blocked_is_yes_no(&row.session_id))
                .unwrap_or(false)
        });
        if let Some(declared) = declared {
            waits.push((
                // The turn that asked: a later turn of the agent is not a new question.
                format!("declared:{}:{}", row.session_id, declared.turn_epoch),
                AttentionKind::TerminalQuestion,
                declared.text.clone(),
                None,
                0,
            ));
        }
        if session.dialog_waits() {
            waits.push((
                format!(
                    "terminal:{}:{}:{}",
                    row.session_id, session.turn_epoch, session.choice_prompt_epoch
                ),
                AttentionKind::TerminalQuestion,
                session
                    .question_text
                    .clone()
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| {
                        "Waiting for your answer. Open the terminal to read it.".into()
                    }),
                None,
                0,
            ));
        }
        for (id, kind, detail, entry_id, since_ms) in waits {
            result.items.push(AttentionItem {
                id,
                kind,
                title: name.into(),
                detail,
                project: row.cwd.clone().unwrap_or_default(),
                connection_id: row.connection_id.clone(),
                target: Some(AttentionTarget::Terminal {
                    session_id: row.session_id.clone(),
                    entry_id,
                    since_ms,
                    parented: row.parent_session.is_some(),
                }),
                ..Default::default()
            });
        }
    }
}

/// Agent failures stay separate from the source-owned question items.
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
