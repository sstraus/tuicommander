//! The last agent that wrote to the phone, and the phone messages that no agent
//! read yet. Both survive a restart; neither is a second mailbox: every message
//! goes through native mail, and its row goes when the agent read it. The native
//! inbox lives in memory, so a restart puts unread messages back in the queue.
use super::{Error, mail::PendingMail, runtime::Runtime, sender::ReplyTarget};
use crate::state::AppState;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};
use tokio::time::Instant;

pub(crate) const SCHEMA: &str = "CREATE TABLE telegram_last_sender (
 one INTEGER PRIMARY KEY CHECK(one=1), peer TEXT NOT NULL, name TEXT NOT NULL);
 CREATE TABLE telegram_kept (
 seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, awaited TEXT NOT NULL, content TEXT NOT NULL);";

/// One inbox holds as many messages, so a full delivery evicts nothing.
pub(super) const CAPACITY: usize = crate::state::AGENT_INBOX_CAPACITY;
/// A delivery that native mail refuses is offered again after this pause.
const RETRY_INTERVAL: Duration = Duration::from_secs(60);

pub(super) struct Sender {
    pub peer: String,
    pub name: String,
}

#[derive(Default)]
pub(super) struct Kept {
    pub last_sender: Option<Sender>,
    /// Messages to deliver, oldest first. `recipient` is the awaited agent, or
    /// empty when none is known. Delivered unread messages have only their row.
    pub mail: VecDeque<PendingMail>,
    retry_at: Option<Instant>,
}

/// Save a message, or the agent that has it now. It keeps its place in the order.
fn save(state: &AppState, mail: &PendingMail) -> Result<(), String> {
    database(state)?
        .execute(
            "INSERT INTO telegram_kept(id,awaited,content) VALUES(?1,?2,?3)
             ON CONFLICT(id) DO UPDATE SET awaited=excluded.awaited",
            params![mail.id, mail.recipient, mail.content],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// The saved message, when it is not read or answered yet.
fn saved(state: &AppState, id: &str) -> Result<Option<PendingMail>, String> {
    database(state)?
        .query_row(
            "SELECT id,awaited,content FROM telegram_kept WHERE id=?1",
            [id],
            pending_mail,
        )
        .optional()
        .map_err(|error| error.to_string())
}

fn pending_mail(row: &rusqlite::Row<'_>) -> rusqlite::Result<PendingMail> {
    Ok(PendingMail {
        id: row.get(0)?,
        recipient: row.get(1)?,
        content: row.get(2)?,
    })
}

fn kept_notice(label: &str) -> String {
    format!(
        "Agent {label} is not available. Your message is kept. It goes to that agent when it returns, or to the next agent that registers for Telegram."
    )
}

fn database(state: &AppState) -> Result<Connection, String> {
    crate::db::open_with(
        &state.data_dir.join(crate::db::TUIC_DB),
        &crate::db::TUIC_SCHEMA,
    )
}

impl Kept {
    pub(super) fn load(state: &AppState) -> Self {
        let load = || -> Result<Self, String> {
            let conn = database(state)?;
            let sql = |error: rusqlite::Error| error.to_string();
            let last_sender = conn
                .query_row("SELECT peer,name FROM telegram_last_sender", [], |row| {
                    Ok(Sender {
                        peer: row.get(0)?,
                        name: row.get(1)?,
                    })
                })
                .optional()
                .map_err(sql)?;
            let mail = conn
                .prepare("SELECT id,awaited,content FROM telegram_kept ORDER BY seq")
                .map_err(sql)?
                .query_map([], pending_mail)
                .map_err(sql)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sql)?;
            Ok(Self {
                last_sender,
                mail,
                retry_at: None,
            })
        };
        load().unwrap_or_else(|error| {
            // The rows stay on disk; the next start of the adapter reads them again.
            tracing::error!(source="telegram", %error, "Cannot read kept Telegram messages");
            super::runtime::alert(state, Error::State);
            Self::default()
        })
    }
}

impl Runtime {
    /// Remember who wrote to the phone, registered or not: a registration ends
    /// with the agent's MCP session, while the user still answers this agent.
    pub(super) fn remember_sender(&mut self, peer: &str) {
        let Some(name) = self.state.peer_agents.get(peer).map(|p| p.name.clone()) else {
            return;
        };
        if let Some(last) = &self.kept.last_sender
            && last.peer == peer
            && last.name == name
        {
            return;
        }
        let saved = database(&self.state).and_then(|conn| {
            conn.execute(
                "INSERT INTO telegram_last_sender(one,peer,name) VALUES(1,?1,?2)
                 ON CONFLICT(one) DO UPDATE SET peer=excluded.peer,name=excluded.name",
                params![peer, name],
            )
            .map_err(|error| error.to_string())
        });
        if let Err(error) = saved {
            tracing::warn!(source="telegram", %error, "Last Telegram sender is not saved");
        }
        self.kept.last_sender = Some(Sender {
            peer: peer.into(),
            name,
        });
    }

    /// The one order of recipients: the quoted agent, the inbound owner (or live
    /// AI Chat), then `awaited`, the agent that wrote last.
    pub(super) fn route(&self, envelope: &Value, awaited: &str) -> Option<String> {
        self.reply_recipient(envelope)
            .or_else(|| self.recipient_peer())
            .or_else(|| self.live_agent(awaited))
    }

    fn live_agent(&self, peer: &str) -> Option<String> {
        self.state
            .resolve_peer_ref_checked(peer)
            .ok()
            .flatten()
            .filter(|peer| self.live_sender(peer))
    }

    /// Keep a message that has no recipient and tell the phone what happens to it.
    pub(super) async fn keep(
        &mut self,
        mut mail: PendingMail,
        chat: i64,
        quoted: Option<ReplyTarget>,
        text: Option<&str>,
    ) -> Result<(), Error> {
        // A reply that quotes another agent waits for that agent, not for the last sender.
        let awaited = self.kept.last_sender.as_ref().filter(|last| {
            quoted
                .as_ref()
                .is_none_or(|quoted| quoted.name == last.name)
        });
        mail.recipient = awaited.map(|last| last.peer.clone()).unwrap_or_default();
        let label = quoted
            .as_ref()
            .map(ReplyTarget::label)
            .or_else(|| awaited.map(|last| format!("\"{}\"", last.name)));
        let full = self.kept.mail.len() >= CAPACITY;
        if !full {
            // Before the cursor moves: a failed write leaves the update with Telegram.
            save(&self.state, &mail).map_err(|error| {
                tracing::error!(source="telegram", %error, "Cannot keep a Telegram message");
                Error::State
            })?;
            self.kept.mail.push_back(mail);
        }
        let outcome = if full {
            "dropped: too many kept messages"
        } else {
            "kept: no agent"
        };
        self.state
            .telegram_recent
            .lock()
            .record("in", "message", outcome, text);
        let notice = match label {
            _ if full => format!(
                "No agent is listening. Your message is not kept: {CAPACITY} messages already wait. Ask an agent in TUICommander to register for Telegram, then send it again."
            ),
            Some(label) => kept_notice(&label),
            None => "No agent is listening. Your message is kept and goes to the next agent that registers. Ask an agent in TUICommander to register for Telegram.".to_owned(),
        };
        match self.outbound.send(chat, &notice, None).await {
            // The message is safe; a second offer would only repeat the notice.
            Err(error) if !full => super::runtime::alert(&self.state, error),
            result => {
                result?;
            }
        }
        Ok(())
    }

    /// Drop a message that an agent read, or that must not be delivered.
    pub(super) fn forget_kept(&mut self, id: &str) {
        self.kept.mail.retain(|mail| mail.id != id);
        let removed = database(&self.state).and_then(|conn| {
            conn.execute("DELETE FROM telegram_kept WHERE id=?1", [id])
                .map_err(|error| error.to_string())
        });
        if let Err(error) = removed {
            tracing::warn!(source="telegram", %error, "A read Telegram message stays saved and can arrive again after a restart");
        }
    }

    /// Follow the unread mail of an agent that registered under a new identity:
    /// the handoff moved it, so the new identity has the message and answers it.
    fn follow_moved_mail(&mut self) {
        for request in &mut self.requests {
            if request.completed.is_some()
                || request.read.is_some()
                || request.stored(&self.state).is_some()
            {
                continue;
            }
            let holder = crate::mcp_http::mcp_transport_peer::mail_holder(&self.state, &request.id);
            let Some(peer) = holder else { continue };
            let moved = saved(&self.state, &request.id).and_then(|mail| {
                let Some(mut mail) = mail else { return Ok(()) };
                mail.recipient = peer.clone();
                save(&self.state, &mail)
            });
            if let Err(error) = moved {
                tracing::warn!(source="telegram", %error, "The new identity that has a Telegram message is not saved");
            }
            request.recipient = super::streaming::Recipient::capture(&self.state, &peer);
            request.peer = peer;
            // The old identity took its registration with it; the agent did not stop.
            if !request.noticed {
                request.failed = false;
                if !self.pending.iter().any(|(id, _)| *id == request.id) {
                    self.pending.push_back((request.id.clone(), request.chat));
                }
            }
        }
    }

    /// No agent that can still read has this unread message.
    fn unread_is_lost(&self, request: &super::streaming::Request) -> bool {
        request.completed.is_none()
            && !request.was_read(&self.state)
            && (request.stored(&self.state).is_none()
                || !(self.live_sender(&request.peer)
                    || self.recipient_peer().as_deref() == Some(request.peer.as_str())))
    }

    /// Queue again every message that its agent did not read before it ended or
    /// lost its inbox. It leaves the old inbox: only one agent may act on it.
    async fn reclaim_unread(&mut self) {
        self.follow_moved_mail();
        let state = self.state.clone();
        let lost: Vec<String> = self
            .requests
            .iter()
            .filter(|request| self.unread_is_lost(request))
            .map(|request| request.id.clone())
            .collect();
        // At quit every terminal ends: the next start offers the saved messages.
        let quitting = || {
            let reasons = &state.session_maps.exit_reasons;
            reasons.iter().any(|reason| reason.value() == "app_quit")
        };
        if lost.is_empty() || quitting() {
            return;
        }
        for id in lost {
            let mut mail = match saved(&state, &id) {
                Ok(Some(mail)) => mail,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(source="telegram", %error, "Cannot read an unread Telegram message of an ended agent");
                    continue;
                }
            };
            // Checked again: the notice of an earlier message waits for the network.
            let index = self
                .requests
                .iter()
                .position(|request| request.id == id && self.unread_is_lost(request));
            let Some(request) = index.and_then(|index| self.requests.remove(index)) else {
                continue;
            };
            self.pending.retain(|(key, _)| key != &id);
            if self
                .outbound
                .active
                .as_ref()
                .is_some_and(|draft| draft.request == id)
            {
                self.outbound.active = None;
            }
            crate::mcp_http::remote_peer::withdraw_forwarded(&state, &request.peer, &id);
            let envelope: Value = serde_json::from_str(&mail.content).unwrap_or_default();
            let last = self.kept.last_sender.as_ref();
            let last = last.map(|last| last.peer.clone()).unwrap_or_default();
            let next = self
                .live_agent(&request.peer)
                .or_else(|| self.route(&envelope, &last))
                .or_else(|| {
                    let coordinator = self.live_agent(request.coordinator.as_deref()?)?;
                    let holds_role = state.orchestrator_peers.contains(&coordinator);
                    holds_role.then_some(coordinator)
                });
            let waits = next.is_none();
            mail.recipient = next.unwrap_or_else(|| request.peer.clone());
            if let Err(error) = save(&state, &mail) {
                tracing::warn!(source="telegram", %error, "The next receiver of a Telegram message is not saved");
            }
            self.kept.mail.push_back(mail);
            self.kept.retry_at = None;
            let allowed = self.outbound.paths.allowlist();
            if waits && allowed.is_ok_and(|ids| ids.contains(&request.chat)) {
                let text = envelope["text"].as_str();
                state
                    .telegram_recent
                    .lock()
                    .record("in", "message", "kept: no agent", text);
                let notice = kept_notice(&format!("\"{}\"", request.name));
                if let Err(error) = self.outbound.send(request.chat, &notice, None).await {
                    super::runtime::alert(&state, error);
                }
            }
        }
    }

    /// Hand over every kept message whose agent returned or that another agent
    /// can take, then name the receiver once.
    pub(super) async fn deliver_kept(&mut self) {
        self.reclaim_unread().await;
        if self.kept.mail.is_empty() || self.kept.retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.kept.retry_at = None;
        let mut delivered = BTreeMap::<(i64, String), usize>::new();
        for mut mail in self.kept.mail.clone() {
            let envelope: Value = serde_json::from_str(&mail.content).unwrap_or_default();
            // The saved agent first: it can still have this message in its inbox.
            let saved = self.live_agent(&mail.recipient);
            let Some(peer) = saved.or_else(|| self.route(&envelope, "")) else {
                continue;
            };
            let chat = envelope["chat_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok());
            let allowed = match self.outbound.paths.allowlist() {
                Ok(ids) => chat.filter(|chat| ids.contains(chat)),
                Err(error) => {
                    tracing::warn!(source="telegram", %error, "Kept Telegram messages wait");
                    self.kept.retry_at = Some(Instant::now() + RETRY_INTERVAL);
                    break;
                }
            };
            let id = mail.id.clone();
            let Some(chat) = allowed else {
                self.state.telegram_recent.lock().record(
                    "in",
                    "message",
                    "rejected: not authorized",
                    None,
                );
                self.forget_kept(&id);
                continue;
            };
            mail.recipient = peer.clone();
            let delivery = match self.hand_over(mail, envelope, false).await {
                Ok(delivery) => delivery,
                Err(error) => {
                    tracing::warn!(source="telegram", %error, "Kept Telegram messages wait");
                    self.kept.retry_at = Some(Instant::now() + RETRY_INTERVAL);
                    break;
                }
            };
            self.kept.mail.retain(|kept| kept.id != id);
            // Only the adapter restarted: the agent's inbox still has this message.
            if delivery["delivery_path"] != "inbox_duplicate" {
                *delivered.entry((chat, peer)).or_default() += 1;
            }
        }
        for ((chat, peer), count) in delivered {
            let messages = if count == 1 { "message" } else { "messages" };
            let notice = format!(
                "{count} kept {messages} delivered to {}.",
                self.receiver(&peer)
            );
            if let Err(error) = self.outbound.send(chat, &notice, None).await {
                super::runtime::alert(&self.state, error);
            }
        }
    }

    /// `"name" (address)` of the agent that received a message.
    pub(super) fn receiver(&self, peer: &str) -> String {
        let name = self
            .state
            .peer_agents
            .get(peer)
            .map_or_else(|| peer.to_owned(), |p| p.name.clone());
        format!("\"{name}\" ({})", self.sender_address(peer))
    }

    /// Give one message to `mail.recipient` through native mail and track its request.
    /// Returns the native delivery receipt.
    pub(super) async fn hand_over(
        &mut self,
        mut mail: PendingMail,
        mut envelope: Value,
        received: bool,
    ) -> Result<Value, Error> {
        // Saved until the agent reads it: the inbox does not survive a restart.
        if let Err(error) = save(&self.state, &mail) {
            tracing::warn!(source="telegram", %error, "A restart before the agent reads this Telegram message loses it");
        }
        if self.reply_recipient(&envelope).is_none()
            && let Some(target) = self.reply_target(&envelope)
        {
            envelope["reply_to_agent"] = json!(target);
            mail.content = serde_json::to_string(&envelope).map_err(|_| Error::Protocol)?;
        }
        // Subscribe before delivery: ACP may wake as soon as the mail is stored.
        let recipient = super::streaming::Recipient::capture(&self.state, &mail.recipient);
        let result = super::native::offer(&self.state, &self.adapter_sid, &mail).await;
        self.state.telegram_recent.lock().record(
            "in",
            "message",
            result
                .as_ref()
                .map(|_| "delivered".into())
                .unwrap_or_else(|error| format!("failed: {error}")),
            envelope["text"].as_str(),
        );
        let delivery = result?;
        crate::progress::answer_from_user(&self.state, &mail.recipient);
        let id = mail.id.clone();
        self.track(mail, recipient)?;
        if let Some(request) = self.requests.iter_mut().find(|r| r.id == id) {
            request.reaction_sent = received.then_some(0);
        }
        Ok(delivery)
    }
}
