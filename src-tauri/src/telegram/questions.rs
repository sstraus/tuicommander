//! Durable receipts route answers independently of the current Telegram owner.
use super::runtime::{Command, HANDLE, Runtime};
use crate::boss_attention::{AttentionItem, AttentionKind, AttentionTarget};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub(crate) const SCHEMA: &str = "CREATE TABLE telegram_questions (
 source TEXT NOT NULL, bot TEXT NOT NULL, chat INTEGER NOT NULL, message INTEGER NOT NULL,
 item_json TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(source,bot));
 CREATE UNIQUE INDEX telegram_question_message ON telegram_questions(bot,chat,message);";

pub(crate) async fn sweep(notices: Vec<(AttentionItem, String)>) {
    if let Some(handle) = HANDLE.get() {
        let _ = handle.send(Command::Questions { notices }).await;
    }
}
fn connect() -> Result<Connection, String> {
    crate::db::open_with(
        &crate::db::path(crate::db::TUIC_DB),
        &crate::db::TUIC_SCHEMA,
    )
}
struct Message {
    item: AttentionItem,
    chat: i64,
    message: i64,
    body: String,
}
fn messages(bot: &str) -> Result<Vec<Message>, String> {
    let conn = connect()?;
    let mut query = conn
        .prepare("SELECT item_json,chat,message,body FROM telegram_questions WHERE bot=?1")
        .map_err(|e| e.to_string())?;
    let rows = query
        .query_map([bot], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    rows.map(|row| {
        let (item, chat, message, body) = row.map_err(|e| e.to_string())?;
        Ok(Message {
            item: serde_json::from_str(&item).map_err(|e| e.to_string())?,
            chat,
            message,
            body,
        })
    })
    .collect()
}
fn remove(bot: &str, id: &str) -> Result<(), String> {
    connect()?
        .execute(
            "DELETE FROM telegram_questions WHERE source=?1 AND bot=?2",
            params![id, bot],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn entry(item: &AttentionItem) -> Option<i64> {
    if item.kind != AttentionKind::ProgressQuestion {
        return None;
    }
    match item.target.as_ref()? {
        AttentionTarget::Progress { entry_id, .. }
        | AttentionTarget::Terminal {
            entry_id: Some(entry_id),
            ..
        } => Some(*entry_id),
        _ => None,
    }
}
fn options(item: &AttentionItem) -> Vec<String> {
    match &item.target {
        Some(AttentionTarget::Question { ticket })
            if item.kind == AttentionKind::QuestionTicket =>
        {
            ticket.options.clone()
        }
        _ if entry(item).is_some() => vec!["Yes".into(), "No".into()],
        _ => Vec::new(),
    }
}
fn supported(item: &AttentionItem) -> bool {
    matches!(&item.target, Some(AttentionTarget::Question { .. }))
        && item.kind == AttentionKind::QuestionTicket
        || entry(item).is_some()
}
fn display(text: &str, budget: usize) -> Result<String, String> {
    if text.encode_utf16().count() <= budget {
        return Ok(text.into());
    }
    let suffix = "... full text in TUICommander";
    Ok(format!(
        "{}{}",
        super::outbound::chunks_with_budget(text, budget - suffix.len())
            .map_err(|e| e.to_string())?[0],
        suffix
    ))
}
fn text(id: &str, body: &str) -> Result<String, String> {
    let marker = format!("\n\nQuestion: {id}");
    Ok(format!(
        "{}{}",
        display(body, 4096 - marker.encode_utf16().count())?,
        marker
    ))
}
// A quoted footer identifies an old/closed notice without retaining message history.
fn quoted_source(envelope: &Value) -> Option<&str> {
    envelope["reply_to_text"]
        .as_str()?
        .rsplit_once("\n\nQuestion: ")
        .map(|(_, id)| id)
        .filter(|id| id.starts_with("bot-question:") || id.starts_with("progress:"))
}
fn result(item: &AttentionItem) -> Result<Option<String>, String> {
    if let Some(AttentionTarget::Question { ticket }) = &item.target {
        return match crate::bots::questions::get_at(
            &crate::db::path(crate::db::TUIC_DB),
            &ticket.id,
        ) {
            Ok(ticket) => {
                let bot = crate::bots::get_at(&crate::db::path(crate::db::TUIC_DB), &ticket.bot_id)
                    .map_err(|e| e.to_string())?;
                Ok(if bot.deleted_ms.is_some() {
                    Some("No longer available".into())
                } else if ticket.delivered {
                    ticket.answer
                } else {
                    None
                })
            }
            Err(crate::bots::BotError::NotFound) => Ok(Some("No longer available".into())),
            Err(error) => Err(error.to_string()),
        };
    }
    let store = crate::progress::ProgressStore::open()?;
    let conn = store.connection()?;
    use rusqlite::OptionalExtension;
    let answered: Option<bool> = conn
        .query_row(
            "SELECT answered FROM reply_context WHERE entry_id=?1 AND binary_question=1",
            [entry(item).ok_or("Not an answerable question")?],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if answered == Some(false) {
        return Ok(None);
    }
    let reply: Option<String> = conn
        .query_row(
            "SELECT payload FROM progress_replies WHERE entry_id=?1 ORDER BY rowid DESC LIMIT 1",
            [entry(item)],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(Some(
        reply
            .and_then(|payload| serde_json::from_str::<Value>(&payload).ok())
            .and_then(|value| match value["answer"].as_bool() {
                Some(yes) => Some(if yes { "Yes" } else { "No" }.to_owned()),
                None => value["text"].as_str().map(str::to_owned),
            })
            .unwrap_or_else(|| match answered {
                Some(_) => "Answered elsewhere".into(),
                None => "No longer available".into(),
            }),
    ))
}
impl Runtime {
    pub(super) async fn question_notices(
        &mut self,
        notices: Vec<(AttentionItem, String)>,
    ) -> Result<(), String> {
        if !self.enabled() {
            return Ok(());
        }
        for saved in messages(&self.config.bot_alias)? {
            let closed: Result<(), String> = async {
                if let Some(answer) = result(&saved.item)? {
                    let body = format!("{}\n\nAnswer: {}", display(&saved.body, 2900)?, display(&answer, 900)?);
                    match self.outbound.call(saved.chat, "editMessageText", json!({"chat_id":saved.chat,"message_id":saved.message,"text":text(&saved.item.id, &body)?,"reply_markup":{"inline_keyboard":[]}})).await {
                        // 400: the message is gone, so no retry can show the answer.
                        Ok(_) | Err(super::Error::Rejected(400)) => {}
                        Err(error) => return Err(error.to_string()),
                    }
                    remove(&self.config.bot_alias, &saved.item.id)?;
                }
                Ok(())
            }.await;
            if let Err(error) = closed {
                tracing::warn!(source="telegram", %error, "Question answer display pending");
            }
        }
        if !crate::question_notices::away(&self.state) {
            return Ok(());
        }
        for (item, body) in notices {
            if let Err(error) = self.question_notice(item, body).await {
                tracing::warn!(source="telegram", %error, "Question notice pending");
            }
        }
        Ok(())
    }
    async fn question_notice(&mut self, item: AttentionItem, body: String) -> Result<(), String> {
        let chat = self.destination().map_err(|e| e.to_string())?;
        if !supported(&item) {
            self.outbound
                .send(chat, &body, None)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if result(&item)?.is_some() {
            return Ok(());
        }
        let previous = messages(&self.config.bot_alias)?
            .into_iter()
            .find(|saved| saved.item.id == item.id);
        let buttons: Vec<_> = options(&item).into_iter().enumerate().map(|(index, label)| json!([{"text":label,"callback_data":format!("q:{}:{index}",item.id)}])).collect();
        let response = self.outbound.call(chat, "sendMessage", json!({"chat_id":chat,"text":text(&item.id,&body)?,"reply_markup":{"inline_keyboard":buttons}})).await.map_err(|e| e.to_string())?;
        let message = response["message_id"]
            .as_i64()
            .ok_or("Missing Telegram message id")?;
        connect()?.execute("INSERT INTO telegram_questions(source,bot,chat,message,item_json,body) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(source,bot) DO UPDATE SET chat=excluded.chat,message=excluded.message,body=excluded.body,item_json=excluded.item_json", params![item.id,self.config.bot_alias,chat,message,serde_json::to_string(&item).map_err(|e| e.to_string())?,body]).map_err(|e| e.to_string())?;
        // Clear last: a failed send keeps the old notice usable, and taps on a
        // replaced message are refused, so a failed clear is harmless.
        if let Some(old) = previous {
            let _ = self.outbound.call(old.chat, "editMessageReplyMarkup", json!({"chat_id":old.chat,"message_id":old.message,"reply_markup":{"inline_keyboard":[]}})).await;
        }
        Ok(())
    }
    async fn question_answer(
        &mut self,
        saved: Message,
        answer: String,
        request_id: String,
    ) -> Result<bool, String> {
        if result(&saved.item)?.is_some() {
            return Ok(false);
        }
        if let Some(AttentionTarget::Question { ticket }) = &saved.item.target {
            let (state, id) = (self.state.clone(), ticket.id.clone());
            tokio::task::spawn_blocking(move || {
                crate::bots::questions::answer(&state, &id, &answer)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        } else {
            let binary = match answer.as_str() {
                "Yes" => Some(true),
                "No" => Some(false),
                _ => None,
            };
            crate::progress::progress_reply(
                self.state.clone(),
                saved.item.project.clone(),
                crate::progress::ProgressReplyInput {
                    entry_id: entry(&saved.item).ok_or("Missing progress question")?,
                    request_id,
                    text: binary.is_none().then_some(answer),
                    answer: binary,
                },
            )
            .await?;
        }
        crate::boss_attention::changed(&self.state);
        if let Err(error) = self.question_notices(Vec::new()).await {
            tracing::warn!(source="telegram", %error, "Question answer display pending");
        }
        Ok(true)
    }
    pub(super) async fn question_callback(
        &mut self,
        chat: i64,
        message: i64,
        token: &str,
    ) -> Result<bool, String> {
        let Some((id, index)) = token
            .strip_prefix("q:")
            .and_then(|token| token.rsplit_once(':'))
        else {
            return Ok(false);
        };
        let Some(saved) = messages(&self.config.bot_alias)?
            .into_iter()
            .find(|saved| saved.item.id == id && saved.chat == chat && saved.message == message)
        else {
            return Ok(false);
        };
        let Some(answer) = index
            .parse::<usize>()
            .ok()
            .and_then(|index| options(&saved.item).get(index).cloned())
        else {
            return Ok(false);
        };
        self.question_answer(saved, answer, format!("telegram:{chat}:{message}"))
            .await
    }
    pub(super) async fn question_reply(&mut self, chat: i64, envelope: &Value) -> Option<bool> {
        let response: Result<Option<bool>, String> = async {
            let Some(message) = envelope["reply_to_message_id"].as_i64() else {
                return Ok(None);
            };
            let quoted = quoted_source(envelope);
            let saved = messages(&self.config.bot_alias)?.into_iter().find(|saved| {
                saved.chat == chat
                    && (saved.message == message || Some(saved.item.id.as_str()) == quoted)
            });
            let closed = match &saved {
                Some(saved) => result(&saved.item)?.is_some(),
                None if quoted.is_some() => true,
                None => return Ok(None),
            };
            let Some(saved) = saved.filter(|_| !closed) else {
                self.outbound
                    .send(chat, "This question message is already closed.", None)
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(Some(true));
            };
            let answer = envelope["text"]
                .as_str()
                .ok_or("Missing reply text")?
                .to_owned();
            self.question_answer(
                saved,
                answer,
                envelope["request_id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("telegram:{chat}:{}", envelope["message_id"])),
            )
            .await
            .map(|accepted| accepted.then_some(true))
        }
        .await;
        match response {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(source="telegram", %error, "Question reply follows ordinary mail route");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        BotApi, Config,
        outbound::Outbound,
        tests::{FakeServer, setup},
    };
    use super::*;
    use crate::{
        bots::{BotInput, BotType, RepositoryScope},
        mcp_http::mcp_transport_session_agent::handle_agent_unified,
    };
    use std::sync::Arc;

    // N2: the second message must not revoke the first; stored routing survives a
    // worker restart, refuses foreign chat/user input, and delivers one answer.
    #[tokio::test]
    async fn two_question_messages_keep_first_answer_route_after_restart() {
        let (root, paths) = setup();
        let _guard = crate::config::set_config_dir_override(root.path().to_owned());
        let state = Arc::new(crate::state::tests_support::make_test_app_state_in(
            root.path(),
        ));
        state
            .desktop_window_focused
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let path = crate::db::path(crate::db::TUIC_DB);
        let bot = |bot_type| {
            crate::bots::create_at(
                &path,
                BotInput {
                    name: format!("{bot_type:?}"),
                    bot_type,
                    harness: "ego".into(),
                    run_config: serde_json::from_value(
                        json!({"name":"bot", "command":"ego", "args":["acp"], "model":"model-a"}),
                    )
                    .unwrap(),
                    repository_scope: match bot_type {
                        BotType::Orchestrator => RepositoryScope::AllRegisteredReadWrite,
                        BotType::Architect => RepositoryScope::AllRegisteredRead,
                    },
                    boundary: "Stay within the task".into(),
                    working_folder: root.path().to_string_lossy().into_owned(),
                    notes_folder: root.path().to_string_lossy().into_owned(),
                    triggers_paused: true,
                    contract_version: "1".into(),
                    current_session_binding: Some("session-1".into()),
                    permission_mode: None,
                },
                1,
            )
            .unwrap()
        };
        let first = bot(BotType::Orchestrator);
        let second = bot(BotType::Architect);
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let ask = |bot: &str, mcp: &str, options: Value| {
            assert_eq!(
                handle_agent_unified(
                    &state,
                    addr,
                    &json!({"action":"register", "tuic_session":bot,"name":bot}),
                    Some(mcp)
                )["tuic_session"],
                bot
            );
            handle_agent_unified(
                &state,
                addr,
                &json!({"action":"question", "question":"Which branch?", "options":options}),
                Some(mcp),
            )["ticket"]["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let first_id = ask(&first.id, "first", json!(["Use main", "Use topic"]));
        let second_id = ask(&second.id, "second", json!([]));
        let mut items = crate::bots::questions::projection_at(&path).unwrap().0;
        items.sort_by_key(|item| item.id != format!("bot-question:{first_id}"));
        let notices = items
            .iter()
            .map(|item| (item.clone(), item.detail.clone()))
            .collect();
        let mut responses: Vec<_> = [17, 18]
            .map(|id| {
                (
                    axum::http::StatusCode::OK,
                    json!({"ok":true,"result":{"message_id":id}}),
                )
            })
            .into();
        responses.push((
            axum::http::StatusCode::OK,
            json!({"ok":true,"result":{"message_id":19}}),
        ));
        responses.push((axum::http::StatusCode::OK, json!({"ok":true,"result":true})));
        let server = FakeServer::start(responses).await;
        let runtime = || {
            let mut worker = Runtime::new(
                state.clone(),
                Config::load(&paths).unwrap().unwrap(),
                paths.clone(),
                "no-owner".into(),
            )
            .unwrap();
            worker.outbound = Outbound::new(
                paths.clone(),
                BotApi::loopback(paths.clone(), server.address),
            );
            worker
        };
        let mut worker = runtime();
        worker.question_notices(notices).await.unwrap();
        let wire = server.requests();
        assert_eq!(wire.len(), 2);
        assert_eq!(
            wire[0].1["reply_markup"],
            json!({"inline_keyboard":[[{"text":"Use main","callback_data":format!("q:bot-question:{first_id}:0")}],[{"text":"Use topic","callback_data":format!("q:bot-question:{first_id}:1")}]]})
        );
        assert_eq!(wire[1].1["reply_markup"], json!({"inline_keyboard":[]}));
        assert!(
            wire[0].1["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
                .as_str()
                .unwrap()
                .len()
                <= 64
        );
        worker
            .question_notices(vec![(
                items
                    .iter()
                    .find(|item| item.id == format!("bot-question:{second_id}"))
                    .unwrap()
                    .clone(),
                "Which branch?".into(),
            )])
            .await
            .unwrap();
        let wire = server.requests();
        assert_eq!(
            wire.iter()
                .map(|(method, _)| method.rsplit('/').next().unwrap())
                .collect::<Vec<_>>(),
            [
                "sendMessage",
                "sendMessage",
                "sendMessage",
                "editMessageReplyMarkup"
            ]
        );
        assert_eq!(
            wire[3].1,
            json!({"chat_id":1111111,"message_id":18,"reply_markup":{"inline_keyboard":[]}})
        );
        drop(worker);
        let mut worker = runtime();
        let tap = |chat, user| json!({"callback_query":{"id":"tap","from":{"id":user},"data":format!("q:bot-question:{first_id}:0"),"message":{"date":1,"message_id":17,"chat":{"id":chat,"type":"private"}}}});
        assert_eq!(
            worker.workflow_callback(&tap(2222222, 2222222)).await,
            Some(Ok(false))
        );
        assert_eq!(
            worker.workflow_callback(&tap(1111111, 2222222)).await,
            Some(Ok(false))
        );
        assert_eq!(
            crate::bots::questions::get_at(&path, &first_id)
                .unwrap()
                .answer,
            None
        );
        assert_eq!(
            worker.workflow_callback(&tap(1111111, 1111111)).await,
            Some(Ok(true))
        );
        assert_eq!(
            worker.workflow_callback(&tap(1111111, 1111111)).await,
            Some(Ok(false))
        );
        assert_eq!(
            crate::bots::questions::get_at(&path, &first_id)
                .unwrap()
                .answer
                .as_deref(),
            Some("Use main")
        );
        assert_eq!(state.agent_inbox.get(&first.id).unwrap().len(), 1);
        assert_eq!(
            crate::bots::questions::get_at(&path, &second_id)
                .unwrap()
                .answer,
            None
        );
        assert_eq!(
            state
                .agent_inbox
                .get(&second.id)
                .map(|mail| mail.len())
                .unwrap_or_default(),
            0
        );
        assert_eq!(
            server
                .requests()
                .iter()
                .find(|(method, body)| method.ends_with("editMessageText")
                    && body["message_id"] == 17)
                .unwrap()
                .1,
            json!({"chat_id":1111111,"message_id":17,"text":format!("Which branch?\n\nAnswer: Use main\n\nQuestion: bot-question:{first_id}"),"reply_markup":{"inline_keyboard":[]}})
        );
        let quote = format!("Which branch?\n\nQuestion: bot-question:{second_id}");
        let foreign = super::super::mail::PendingMail { id:"foreign".into(),recipient:String::new(),content:json!({"chat_id":"2222222","reply_to_message_id":19,"reply_to_text":quote,"text":"Use release"}).to_string() };
        assert_eq!(
            worker.deliver(foreign).await.unwrap(),
            json!({"accepted":false})
        );
        // A stored bot keeps its existing durable mail address while offline, and
        // a reply to the replaced notice (18) still answers the open question.
        state.peer_agents.remove(&second.id);
        let update = json!({"update_id":10,"message":{"message_id":20,"from":{"id":1111111},"chat":{"id":1111111,"type":"private"},"text":"Use release","reply_to_message":{"message_id":18,"text":quote}}});
        let mail = super::super::mail::Update::parse(
            &update,
            &paths.allowlist_entries().unwrap(),
            "test-bot",
            "",
        )
        .unwrap()
        .mail
        .unwrap();
        assert_eq!(
            worker.deliver(mail).await.unwrap(),
            json!({"accepted":true})
        );
        let ticket = crate::bots::questions::get_at(&path, &second_id).unwrap();
        assert_eq!(
            (ticket.answer.as_deref(), ticket.delivered),
            (Some("Use release"), true)
        );
        assert_eq!(state.agent_inbox.get(&second.id).unwrap().len(), 1);
        state.mail_subscriptions.action(
            &state.data_dir,
            &second.id,
            &json!({"action":"subscribe","subscription_id":"telegram-proof","filter":"all"}),
        );
        let batch = state.mail_subscriptions.action(
            &state.data_dir,
            &second.id,
            &json!({"action":"inbox","subscription_id":"telegram-proof"}),
        );
        assert_eq!(
            batch["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|mail| json!({"id":mail["id"],"content":mail["content"]}))
                .collect::<Vec<_>>(),
            vec![
                json!({"id":second_id,"content":format!("Answer to your non-blocking question {second_id} (session session-1):\nUse release")})
            ]
        );
        let late = json!({"reply_to_message_id":19,"reply_to_text":quote,"text":"Another answer"});
        assert_eq!(worker.question_reply(1111111, &late).await, Some(true));
        assert_eq!(
            server.requests().last().unwrap().1["text"],
            "This question message is already closed."
        );
        assert_eq!(state.agent_inbox.get(&second.id).unwrap().len(), 1);
    }
}
