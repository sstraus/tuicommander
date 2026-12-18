//! Optional questions are records and normal mail, never an action permission.
use super::*;
use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget, BotAttribution};

pub(crate) const SCHEMA: &str = "CREATE TABLE bot_questions (
 id TEXT PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 session_id TEXT NOT NULL, question TEXT NOT NULL, answer TEXT,
 created_ms INTEGER NOT NULL, answered_ms INTEGER, delivered INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX bot_questions_retention ON bot_questions(answered_ms);";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Question {
    pub id: String,
    pub bot_id: String,
    pub session_id: String,
    pub question: String,
    pub answer: Option<String>,
    pub created_ms: i64,
    pub answered_ms: Option<i64>,
    pub delivered: bool,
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
fn read(conn: &Connection, id: &str) -> Result<Question, BotError> {
    conn.query_row("SELECT id,bot_id,session_id,question,answer,created_ms,answered_ms,delivered FROM bot_questions WHERE id=?1", [id], |row| Ok(Question {
        id: row.get(0)?, bot_id: row.get(1)?, session_id: row.get(2)?, question: row.get(3)?,
        answer: row.get(4)?, created_ms: row.get(5)?, answered_ms: row.get(6)?, delivered: row.get(7)?,
    })).optional().map_err(store_error)?.ok_or(BotError::NotFound)
}
pub(crate) fn get_at(path: &Path, id: &str) -> Result<Question, BotError> {
    read(&connect(path)?, id)
}

/// The peer id of a BotRuntime connection is the durable bot id.
pub(crate) fn request_at(
    path: &Path,
    peer: &str,
    question: &str,
    now: i64,
) -> Result<Question, BotError> {
    if question.trim().is_empty() || question.len() > crate::state::AGENT_MESSAGE_MAX_BYTES {
        return Err(invalid("Question must be nonempty and at most 64 KiB"));
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let bot = super::read(&tx, peer)?;
    if bot.deleted_ms.is_some() {
        return Err(BotError::NotFound);
    }
    let session = bot
        .definition
        .current_session_binding
        .as_deref()
        .ok_or_else(|| invalid("Bot has no current session"))?;
    let id = uuid::Uuid::new_v4().to_string();
    tx.execute("INSERT INTO bot_questions(id,bot_id,session_id,question,created_ms) VALUES(?1,?2,?3,?4,?5)", params![id,peer,session,question,now]).map_err(store_error)?;
    let question = read(&tx, &id)?;
    tx.commit().map_err(store_error)?;
    Ok(question)
}
fn reply_text(question: &Question) -> String {
    format!(
        "Answer to your non-blocking question {} (session {}):\n{}",
        question.id,
        question.session_id,
        question.answer.as_deref().unwrap_or_default()
    )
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
        let item = AttentionItem {
            id: format!("bot-question:{}", question.id),
            kind: AttentionKind::QuestionTicket,
            title: format!("{} › Non-blocking question", bot.definition.name),
            detail: question.question.clone(),
            options: Vec::new(),
            project: String::new(),
            connection_id: None,
            plan_id: None,
            story: None,
            bot: Some(BotAttribution {
                id: bot.id,
                name: bot.definition.name,
            }),
            target: Some(AttentionTarget::Question {
                ticket: question.clone(),
            }),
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
}
