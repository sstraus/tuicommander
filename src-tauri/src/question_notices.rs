//! One retry schedule for the current source-owned questions. Restarting retries them.
use crate::{
    AppState,
    boss_attention::{AttentionItem, AttentionKind, AttentionTarget},
};
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
struct Schedule {
    since: u64,
    next: u64,
    sent: u8,
    push_next: u64,
    pushed: u8,
}

fn due(next: &mut u64, sent: &mut u8, now: u64) -> bool {
    if *sent > 6 || now < *next {
        return false;
    }
    *sent += 1;
    *next = now.saturating_add(if *sent == 1 { 120_000 } else { 600_000 });
    true
}

pub(crate) struct Notices(HashMap<String, Schedule>);
impl Notices {
    pub(crate) fn new() -> Self {
        Self(HashMap::new())
    }
    pub(crate) async fn sweep(&mut self, state: &Arc<AppState>, now: u64) {
        let Ok(snapshot) = crate::boss_attention::questions(state.clone()).await else {
            return;
        };
        let items = &snapshot.items;
        let before = self.0.len();
        let added = items.iter().any(|item| !self.0.contains_key(&item.id));
        if snapshot.warnings.is_empty()
            && matches!(
                snapshot.fabbrica.state,
                crate::fabbrica_attention::FabbricaState::Ready
                    | crate::fabbrica_attention::FabbricaState::Absent
            )
        {
            self.0
                .retain(|id, _| items.iter().any(|item| &item.id == id));
        }
        let away = away(state);
        let mut telegram = Vec::new();
        for item in items {
            let schedule = self.0.entry(item.id.clone()).or_insert_with(|| Schedule {
                since: now,
                ..Default::default()
            });
            if matches!(
                item.target,
                Some(AttentionTarget::Terminal { parented: true, .. })
            ) && now.saturating_sub(schedule.since) < 300_000
            {
                continue;
            }
            let body = if item.kind == AttentionKind::AcpPermission {
                "AI Chat: response needed".into()
            } else if item.detail.trim().is_empty() {
                format!("{} needs an answer", item.title)
            } else {
                format!("{}: {}", item.title, item.detail)
            };
            if due(&mut schedule.next, &mut schedule.sent, now) {
                let event = crate::state::AppEvent::McpToast {
                    title: "Needs you".into(),
                    message: Some(body.clone()),
                    level: "warn".into(),
                    sound: Some("question".into()),
                    urgency: "urgent".into(),
                    origin_repo_path: Some(item.project.clone()),
                    origin_session_id: match &item.target {
                        Some(AttentionTarget::Terminal { session_id, .. }) => {
                            Some(session_id.clone())
                        }
                        _ => None,
                    },
                    question_id: Some(item.id.clone()),
                };
                crate::state::notify_user(state, event);
                telegram.push((item.clone(), body.clone()));
            }
            // A present user or a missing device does not spend the phone's retry budget.
            if away
                && AppState::mobile_push_ready(state)
                && due(&mut schedule.push_next, &mut schedule.pushed, now)
            {
                AppState::send_mobile_push_url(state, destination(item), &body);
            }
        }
        crate::telegram::questions::sweep(telegram).await;
        if added || before != self.0.len() {
            crate::boss_attention::changed(state);
        }
    }
}

fn destination(item: &AttentionItem) -> String {
    match &item.target {
        Some(AttentionTarget::Terminal { session_id, .. }) => format!(
            "/mobile/session/{}",
            url::form_urlencoded::byte_serialize(session_id.as_bytes()).collect::<String>()
        ),
        Some(AttentionTarget::Acp { session_id, .. }) => format!(
            "/mobile?acpSessionId={}",
            url::form_urlencoded::byte_serialize(session_id.as_bytes()).collect::<String>()
        ),
        _ => "/mobile".into(),
    }
}

pub(crate) fn away(state: &AppState) -> bool {
    let focused = state
        .desktop_window_focused
        .load(std::sync::atomic::Ordering::Relaxed);
    crate::state::mobile_push_away(
        focused,
        if focused {
            crate::state::hid_idle_seconds()
        } else {
            None
        },
    )
}
