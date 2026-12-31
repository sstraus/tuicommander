//! Optional questions are records and normal mail, never an action permission.
use super::*;
use crate::boss_attention::{
    AttentionItem, AttentionKind, AttentionTarget, BotAttribution, StoryContext,
};

pub(crate) const SCHEMA: &str = "CREATE TABLE bot_questions (
 id TEXT PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 session_id TEXT NOT NULL, question TEXT NOT NULL, answer TEXT,
 created_ms INTEGER NOT NULL, answered_ms INTEGER, delivered INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX bot_questions_retention ON bot_questions(answered_ms);";

/// Names the Owner action a refused delivery waits for. It grants nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeliveryPermission {
    pub project: String,
    /// Published revision to allow; 0 when the workflow is not installed.
    pub revision: i64,
    pub plan_id: Option<String>,
    pub story: Option<StoryContext>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Question {
    pub id: String,
    pub bot_id: String,
    pub session_id: String,
    pub question: String,
    pub answer: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Box<DeliveryPermission>>,
    pub created_ms: i64,
    pub answered_ms: Option<i64>,
    pub delivered: bool,
}
/// An unanswered question as another bot reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenQuestion {
    pub id: String,
    /// Name of the bot that asked.
    pub bot: String,
    pub question: String,
    pub options: Vec<String>,
    /// Only a delivery permission request records its project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub created_ms: i64,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Command {
    Get { id: String },
    Answer { id: String, answer: String },
}
fn invalid(error: &str) -> BotError {
    BotError::InvalidInput {
        error: error.into(),
    }
}
fn json_column<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(index)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}
fn read(conn: &Connection, id: &str) -> Result<Question, BotError> {
    conn.query_row("SELECT id,bot_id,session_id,question,answer,created_ms,answered_ms,delivered,options,COALESCE(delivery,'null') FROM bot_questions WHERE id=?1", [id], |row| Ok(Question {
        id: row.get(0)?, bot_id: row.get(1)?, session_id: row.get(2)?, question: row.get(3)?,
        answer: row.get(4)?, created_ms: row.get(5)?, answered_ms: row.get(6)?, delivered: row.get(7)?, options: json_column(row, 8)?, delivery: json_column(row, 9)?,
    })).optional().map_err(store_error)?.ok_or(BotError::NotFound)
}
pub(crate) fn get_at(path: &Path, id: &str) -> Result<Question, BotError> {
    read(&connect(path)?, id)
}

fn insert(
    conn: &Connection,
    bot: &Bot,
    question: &str,
    options: &[String],
    delivery: Option<&DeliveryPermission>,
    now: i64,
) -> Result<Question, BotError> {
    let session = bot
        .definition
        .current_session_binding
        .as_deref()
        .ok_or_else(|| invalid("Bot has no current session"))?;
    let id = uuid::Uuid::new_v4().to_string();
    let options = serde_json::to_string(options).map_err(store_error)?;
    let delivery = delivery
        .map(serde_json::to_string)
        .transpose()
        .map_err(store_error)?;
    conn.execute("INSERT INTO bot_questions(id,bot_id,session_id,question,created_ms,options,delivery) VALUES(?1,?2,?3,?4,?5,?6,?7)", params![id,bot.id,session,question,now,options,delivery]).map_err(store_error)?;
    read(conn, &id)
}

/// The peer id of a BotRuntime connection is the durable bot id.
pub(crate) fn request_with_options_at(
    path: &Path,
    peer: &str,
    question: &str,
    options: &[String],
    now: i64,
) -> Result<Question, BotError> {
    if question.trim().is_empty() || question.len() > crate::state::AGENT_MESSAGE_MAX_BYTES {
        return Err(invalid("Question must be nonempty and at most 64 KiB"));
    }
    if options.len() > 8
        || options.iter().any(|label| {
            label.trim().is_empty()
                || label.encode_utf16().count() > 64
                || label.chars().any(char::is_control)
        })
    {
        return Err(invalid(
            "Provide at most eight nonempty options of at most 64 UTF-16 units",
        ));
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = super::read(&tx, peer)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    let question = insert(&tx, &bot, question, options, None, now)?;
    tx.commit().map_err(store_error)?;
    Ok(question)
}
fn open_delivery(conn: &Connection, bot: &str, project: &str) -> Result<Option<String>, BotError> {
    conn.query_row(
        "SELECT id FROM bot_questions WHERE bot_id=?1 AND delivered=0 AND json_extract(delivery,'$.project')=?2",
        [bot, project],
        |row| row.get(0),
    )
    .optional()
    .map_err(store_error)
}
/// Why the permission of a bot does not cover the start of a delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unallowed {
    /// No permission for the published workflow.
    Missing,
    /// The permission names this earlier revision of the published workflow.
    EarlierRevision(i64),
    /// The allowed revision holds older delivery scripts, so a new one must come first.
    OlderScripts,
}
impl Unallowed {
    /// Only an earlier revision needs a sentence; `whose` addresses its reader.
    pub(crate) fn sentence(self, whose: &str, revision: i64) -> Option<String> {
        let Self::EarlierRevision(allowed) = self else {
            return None;
        };
        Some(format!(
            "{whose} permission covers revision {allowed}. Revision {revision} needs a new \"Allow\"."
        ))
    }
}
/// Keep one open ticket per bot and project. `seen` is the pin that caused the
/// refusal: false means that the Owner changed it since, so check again instead
/// of opening a ticket that no later Allow would close.
/// The text for older scripts avoids "Run delivery workflow", which also starts a run of the story.
pub(crate) fn request_delivery_at(
    path: &Path,
    bot: &str,
    request: &DeliveryPermission,
    seen: Option<&DeliveryLimit>,
    reason: Unallowed,
    now: i64,
) -> Result<bool, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = super::read(&tx, bot)?;
    if bot.delivery_limits.get(&request.project) != seen {
        return Ok(false);
    }
    let revision = if request.revision == 0 {
        "not installed yet: enter the project test command first".into()
    } else if reason == Unallowed::OlderScripts {
        format!(
            "revision {} has older delivery scripts: select \"Stop allowing\", then \"Allow\" once to update them and once more to allow the new revision",
            request.revision
        )
    } else {
        format!("revision {}", request.revision)
    };
    let earlier = reason
        .sentence("Your", request.revision)
        .map_or_else(String::new, |sentence| format!("{sentence} "));
    let text = format!(
        "{earlier}Allow story delivery in {} ({revision}). In Stories, open the story's Delivery workflow section, check the commands and select \"Allow\". An answer here does not grant the permission.",
        request.project
    );
    if let Some(id) = open_delivery(&tx, &bot.id, &request.project)? {
        tx.execute(
            "UPDATE bot_questions SET question=?2,delivery=?3 WHERE id=?1 AND answer IS NULL",
            params![
                id,
                text,
                serde_json::to_string(request).map_err(store_error)?
            ],
        )
        .map_err(store_error)?;
    } else {
        insert(&tx, &bot, &text, &[], Some(request), now)?;
    }
    tx.commit().map_err(store_error)?;
    Ok(true)
}
/// The Owner's Allow closes the open ticket and wakes the bot by its answer mail.
pub(crate) fn delivery_allowed(
    state: &std::sync::Arc<crate::AppState>,
    bot: &str,
    project: &str,
    revision: i64,
) -> Result<(), BotError> {
    let open = open_delivery(
        &connect(&crate::db::path(crate::db::TUIC_DB))?,
        bot,
        project,
    )?;
    if let Some(id) = open {
        answer(
            state,
            &id,
            &format!("The Owner allowed story delivery in {project}, revision {revision}."),
        )?;
    }
    Ok(())
}
#[cfg(test)]
pub(crate) fn request_at(
    path: &Path,
    peer: &str,
    question: &str,
    now: i64,
) -> Result<Question, BotError> {
    request_with_options_at(path, peer, question, &[], now)
}
pub(crate) fn settle_at(
    path: &Path,
    peer: &str,
    id: &str,
    answer: &str,
    now: i64,
) -> Result<(Question, bool), BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let question = read(&tx, id)?;
    if question.bot_id != peer {
        return Err(BotError::NotFound);
    }
    if question.answer.is_some() {
        return Ok((question, false));
    }
    if question.delivery.is_some() {
        return Err(invalid(
            "Only the user can close a delivery permission request",
        ));
    }
    if answer.trim().is_empty() || answer.len() > crate::state::AGENT_MESSAGE_MAX_BYTES {
        return Err(invalid("Answer must be nonempty and at most 64 KiB"));
    }
    tx.execute(
        "UPDATE bot_questions SET answer=?2,answered_ms=?3,delivered=1 WHERE id=?1",
        params![id, answer, now],
    )
    .map_err(store_error)?;
    let question = read(&tx, id)?;
    tx.commit().map_err(store_error)?;
    Ok((question, true))
}
fn reply_text(question: &Question) -> String {
    let mut text = format!(
        "Answer to your non-blocking question {} (session {}):\n{}",
        question.id,
        question.session_id,
        question.answer.as_deref().unwrap_or_default()
    );
    if question.delivery.is_some() {
        text.push_str("\n\nOnly start_delivery checks the permission. If the user still wants this delivery, call it again with the same arguments, including `publish: false` if you sent it; a refusal opens the request again.");
    }
    text
}
fn save_answer(path: &Path, id: &str, answer: &str, now: i64) -> Result<Question, BotError> {
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let mut question = read(&tx, id)?;
    if answer.trim().is_empty() {
        return Err(invalid("Answer must not be empty"));
    }
    if question
        .answer
        .as_ref()
        .is_some_and(|saved| saved != answer)
    {
        return Err(invalid("This question already has a different answer"));
    }
    question.answer = Some(answer.into());
    if reply_text(&question).len() > crate::state::AGENT_MESSAGE_MAX_BYTES {
        return Err(invalid("Answer exceeds the normal mail size limit"));
    }
    tx.execute(
        "UPDATE bot_questions SET answer=?2,answered_ms=COALESCE(answered_ms,?3) WHERE id=?1",
        params![id, answer, now],
    )
    .map_err(store_error)?;
    let question = read(&tx, id)?;
    tx.commit().map_err(store_error)?;
    Ok(question)
}
pub(crate) fn answer(
    state: &std::sync::Arc<crate::AppState>,
    id: &str,
    text: &str,
) -> Result<Question, BotError> {
    let path = crate::db::path(crate::db::TUIC_DB);
    let question = save_answer(&path, id, text, crate::db::retention::now_ms())?;
    crate::boss_attention::changed(state);
    if !question.delivered {
        crate::mcp_http::progress_reply_mail(
            state,
            Some(&question.bot_id),
            None,
            &reply_text(&question),
            &question.id,
        )
        .map_err(store_error)?;
        connect(&path)?
            .execute("UPDATE bot_questions SET delivered=1 WHERE id=?1", [id])
            .map_err(store_error)?;
        crate::boss_attention::changed(state);
    }
    get_at(&path, id)
}
/// The unanswered questions of every live bot, oldest first, without those that
/// belong to another project.
pub(crate) fn open_at(path: &Path, project: &str) -> Result<Vec<OpenQuestion>, BotError> {
    let conn = connect(path)?;
    let mut query = conn
        .prepare(
            "SELECT q.id,json_extract(b.document_json,'$.name'),q.question,q.options,
        json_extract(q.delivery,'$.project'),q.created_ms
        FROM bot_questions q JOIN bots b ON b.id=q.bot_id
        WHERE q.answer IS NULL AND b.deleted_ms IS NULL
        AND COALESCE(json_extract(q.delivery,'$.project'),?1)=?1
        ORDER BY q.created_ms,q.id",
        )
        .map_err(store_error)?;
    query
        .query_map([project], |row| {
            Ok(OpenQuestion {
                id: row.get(0)?,
                bot: row.get(1)?,
                question: row.get(2)?,
                options: json_column(row, 3)?,
                project: row.get(4)?,
                created_ms: row.get(5)?,
            })
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(store_error)
}
pub(crate) fn projection_at(
    path: &Path,
) -> Result<(Vec<AttentionItem>, Vec<AttentionItem>), BotError> {
    let conn = connect(path)?;
    let mut query = conn.prepare("SELECT id FROM bot_questions WHERE delivered=0 OR id IN (SELECT id FROM bot_questions WHERE delivered=1 ORDER BY answered_ms DESC,id DESC LIMIT 20) ORDER BY created_ms,id").map_err(store_error)?;
    let ids = query
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(store_error)?;
    let mut pending = Vec::new();
    let mut resolved = Vec::new();
    for id in ids {
        let question = read(&conn, &id)?;
        let bot = super::read(&conn, &question.bot_id)?;
        if bot.deleted_ms.is_some() {
            continue;
        }
        let delivery = question.delivery.as_ref();
        let label = if delivery.is_some() {
            "Delivery permission"
        } else {
            "Non-blocking question"
        };
        let item = AttentionItem {
            id: format!("bot-question:{}", question.id),
            kind: AttentionKind::QuestionTicket,
            title: format!("{} › {label}", bot.definition.name),
            detail: question.question.clone(),
            options: Vec::new(),
            project: delivery.map_or_else(String::new, |d| d.project.clone()),
            connection_id: None,
            plan_id: delivery.and_then(|d| d.plan_id.clone()),
            story: delivery.and_then(|d| d.story.clone()),
            bot: Some(BotAttribution {
                id: bot.id,
                name: bot.definition.name,
            }),
            target: Some(AttentionTarget::Question {
                ticket: question.clone(),
            }),
            since_ms: None,
            not_installed: false,
        };
        if question.delivered {
            resolved.push(item);
        } else {
            pending.push(item);
        }
    }
    Ok((pending, resolved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_http::mcp_transport_session_agent::handle_agent_unified;
    use serde_json::json;
    // Catches: asking a plain question starts/blocks an ACP turn, attribution is
    // caller-selected, answers overwrite each other, or retries duplicate normal mail.
    #[tokio::test]
    async fn plain_question_returns_immediately_and_answer_uses_one_normal_mail() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        let path = crate::db::path(crate::db::TUIC_DB);
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let registration = handle_agent_unified(
            &state,
            addr,
            &json!({"action":"register","tuic_session":bot.id,"name":"Question Bot"}),
            Some("question-mcp"),
        );
        assert_eq!(registration["tuic_session"], bot.id);
        let reply = handle_agent_unified(
            &state,
            addr,
            &json!({"action":"question","question":"Which branch should I use?"}),
            Some("question-mcp"),
        );
        let ticket: Question = serde_json::from_value(reply["ticket"].clone()).unwrap();
        assert_eq!(ticket.bot_id, bot.id);
        assert_eq!(ticket.session_id, "session-1");
        assert!(ticket.answer.is_none());
        assert!(
            state.acp.chat_snapshots().is_empty(),
            "Plain questions must not start a blocking ACP interaction"
        );
        let (pending, resolved) = projection_at(&path).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(resolved.len(), 0);
        assert_eq!(pending[0].kind, AttentionKind::QuestionTicket);
        assert_eq!(pending[0].bot.as_ref().unwrap().id, bot.id);
        // A second independent action is accepted while the first question is unanswered.
        let second = handle_agent_unified(
            &state,
            addr,
            &json!({"action":"question","question":"A separate question"}),
            Some("question-mcp"),
        );
        assert!(second["ticket"]["id"].is_string());
        let answered = answer(&state, &ticket.id, "Use feat/review").unwrap();
        assert_eq!(answered.answer.as_deref(), Some("Use feat/review"));
        assert!(answered.delivered);
        answer(&state, &ticket.id, "Use feat/review").unwrap();
        assert!(answer(&state, &ticket.id, "Overwrite from another device").is_err());
        let mail = state.agent_inbox.get(&bot.id).unwrap();
        assert_eq!(mail.len(), 1);
        assert_eq!(mail[0].from_tuic_session, "user");
        assert!(mail[0].content.ends_with("Use feat/review"));
        drop(mail);
        let (pending, resolved) = projection_at(&path).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].detail, "Which branch should I use?");
        assert_eq!(state.acp.chat_snapshots().len(), 0);
        assert_eq!(get_at(&path, &ticket.id).unwrap(), answered);
    }
    // N2 MCP request semantics and backend Needs-you projection: an explicit ID
    // must resolve only the caller's question, with no reply mail or answer loss.
    #[tokio::test]
    async fn chat_settlement_resolves_only_the_bound_bots_ticket() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        let path = crate::db::path(crate::db::TUIC_DB);
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        let other = create_at(&path, super::super::tests::input(BotType::Architect), 1).unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let call =
            |args: serde_json::Value| handle_agent_unified(&state, addr, &args, Some("settle-mcp"));
        let registered =
            call(json!({"action":"register","tuic_session":bot.id,"name":"Settlement Bot"}));
        assert_eq!(registered["tuic_session"], bot.id);
        let ticket =
            call(json!({"action":"question","question":"Which branch?"}))["ticket"].clone();
        let id = ticket["id"].as_str().unwrap();
        let unrelated = request_at(&path, &bot.id, "Which repository?", 2).unwrap();
        let foreign = request_at(&path, &other.id, "Other bot's question", 2).unwrap();
        assert_eq!(projection_at(&path).unwrap().0.len(), 3);
        assert!(
            call(json!({"action":"question","id":foreign.id,"answer":"main"}))["error"].is_object()
        );
        assert!(
            call(json!({"action":"question","id":"missing","answer":"main"}))["error"].is_object()
        );
        assert!(call(json!({"action":"question","id":id,"answer":" "}))["error"].is_object());
        assert!(call(json!({"action":"question","question":"ambiguous","id":id,"answer":"main"}))["error"].is_string());
        let settled = call(json!({"action":"question","id":id,"answer":"Use main"}));
        assert_eq!(settled["settled"], true);
        assert_eq!(settled["ticket"]["answer"], "Use main");
        assert_eq!(settled["ticket"]["delivered"], true);
        assert!(settled["ticket"]["answeredMs"].is_i64());
        assert_eq!(
            call(json!({"action":"question","id":id,"answer":"Overwrite"})),
            json!({"ticket":settled["ticket"],"settled":false})
        );
        let (pending, resolved) = projection_at(&path).unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, format!("bot-question:{id}"));
        assert_eq!(get_at(&path, &unrelated.id).unwrap().answer, None);
        assert_eq!(get_at(&path, &foreign.id).unwrap().answer, None);
        assert_eq!(
            state
                .agent_inbox
                .get(&bot.id)
                .map(|mail| mail.len())
                .unwrap_or_default(),
            0
        );
        let answered = answer(&state, &unrelated.id, "Use this repository").unwrap();
        assert_eq!(
            call(json!({"action":"question","id":unrelated.id,"answer":"Different chat answer"})),
            json!({"ticket":answered,"settled":false})
        );
        assert_eq!(state.agent_inbox.get(&bot.id).unwrap().len(), 1);
    }
    // N2 MCP reply semantics: the project view of a bot holds each question that waits for
    // the user. Catches: a missing question of another bot, an answered question, a delivery
    // permission of another project, and questions in the view of a caller that is no bot.
    #[test]
    fn project_view_of_a_bot_lists_the_open_questions_of_every_bot() {
        use crate::stories::{StoryAction, StoryReply, story_action_for_acp_peer};
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = crate::state::tests_support::make_test_app_state_in(root.path());
        let path = crate::db::path(crate::db::TUIC_DB);
        let project = root.path().join("tally");
        std::fs::create_dir(&project).unwrap();
        let project = tuic_ipc::paths::canonical_path(&project).unwrap();
        crate::config::replace_repositories_for_test(json!({"repos": {
            project.to_string_lossy(): {"displayName":"tally"}
        }}))
        .unwrap();
        let bot = create_at(&path, super::super::tests::input(BotType::Orchestrator), 1).unwrap();
        let mut input = super::super::tests::input(BotType::Architect);
        input.current_session_binding = Some("session-2".into());
        let architect = create_at(&path, input, 1).unwrap();
        let options = ["Comma".to_string(), "Space".to_string()];
        let open =
            request_with_options_at(&path, &architect.id, "Which separator?", &options, 2).unwrap();
        let answered = request_at(&path, &architect.id, "Which name?", 3).unwrap();
        settle_at(&path, &architect.id, &answered.id, "tally", 4).unwrap();
        let elsewhere = DeliveryPermission {
            project: "/other".into(),
            revision: 1,
            plan_id: None,
            story: None,
        };
        assert!(
            request_delivery_at(&path, &bot.id, &elsewhere, None, Unallowed::Missing, 5).unwrap()
        );
        let _bot_journal = state.acp.test_peer_journal(&bot.id);
        let _agent_journal = state.acp.test_peer_journal("no-bot");
        let view = |peer: &str| {
            let action: StoryAction =
                serde_json::from_value(json!({"action":"project_story_view","filter":{}})).unwrap();
            let reply = story_action_for_acp_peer(&state, peer, &project, action).unwrap();
            assert!(matches!(reply, StoryReply::ProjectStoryView(_)));
            serde_json::to_value(reply).unwrap()["value"]["openQuestions"].clone()
        };
        assert_eq!(
            view(&bot.id),
            json!([{"id":open.id,"bot":"architect","question":"Which separator?",
                "options":["Comma","Space"],"createdMs":2}])
        );
        assert_eq!(view("no-bot"), serde_json::Value::Null);
    }
}
