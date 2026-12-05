//! `window.open` and `target=_blank` open a new target: TUIC adopts it as a
//! tab of its own (wired like any tab) and tells the UI to show it.
use super::events::{self, BrowserEvent};
use super::service;
use super::session_notices::Popup;
use crate::AppState;
use std::sync::Arc;
use tokio::sync::broadcast::{Receiver, error::RecvError};

pub(crate) async fn listen(
    state: Arc<AppState>,
    opener_tab: u64,
    own_target: String,
    mut popups: Receiver<Popup>,
) {
    loop {
        let popup = match popups.recv().await {
            Ok(popup) => popup,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => break,
        };
        if popup.opener != own_target {
            continue;
        }
        let repo = service::entry(opener_tab).and_then(|t| t.pages.agent.repo.clone());
        match service::adopt(state.clone(), popup.page, repo.clone()).await {
            // On the opener's stream: the UI that shows the opener opens the new tab.
            Ok(id) => events::emit(
                &state,
                opener_tab,
                &BrowserEvent::Popup {
                    tab_id: id.to_string(),
                    url: popup.url,
                },
            ),
            Err(error) => tracing::warn!("browser: popup could not be adopted: {error}"),
        }
    }
}
