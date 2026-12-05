//! Navigation state and the `ready` event of a Browser tab.
use super::events::{self, BrowserEvent};
use crate::AppState;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::browser::GetVersionParams;
use chromiumoxide::cdp::browser_protocol::page::{
    EventFrameNavigated, EventFrameStartedLoading, EventLoadEventFired, GetLayoutMetricsParams,
    GetNavigationHistoryParams, NavigateParams,
};
use futures_util::StreamExt;
use std::sync::Arc;

/// The whole navigation state in one event.
async fn navigated(page: &Page, loading: bool) -> BrowserEvent {
    let history = page
        .execute(GetNavigationHistoryParams::default())
        .await
        .ok();
    let (back, forward) = history.map_or((false, false), |h| {
        let index = usize::try_from(h.result.current_index).unwrap_or(0);
        (index > 0, index + 1 < h.result.entries.len())
    });
    BrowserEvent::Navigated {
        url: page.url().await.ok().flatten().unwrap_or_default(),
        title: page.get_title().await.ok().flatten().unwrap_or_default(),
        can_go_back: back,
        can_go_forward: forward,
        loading,
    }
}

pub(crate) async fn listen(
    state: Arc<AppState>,
    id: u64,
    page: Page,
    pages: Arc<super::page_state::PageState>,
) {
    let (Ok(mut navigated_ev), Ok(mut started), Ok(mut loaded)) = (
        page.event_listener::<EventFrameNavigated>().await,
        page.event_listener::<EventFrameStartedLoading>().await,
        page.event_listener::<EventLoadEventFired>().await,
    ) else {
        return;
    };
    let browser = page
        .execute(GetVersionParams::default())
        .await
        .map_or_else(|_| "chromium".to_string(), |v| v.result.product);
    let viewport = size_of(&page).await;
    events::emit(
        &state,
        id,
        &BrowserEvent::Ready {
            browser,
            viewport_width: viewport.0,
            viewport_height: viewport.1,
            downloads_dir: Some(
                super::downloads::downloads_dir()
                    .to_string_lossy()
                    .into_owned(),
            ),
        },
    );
    loop {
        let loading = tokio::select! {
            Some(event) = navigated_ev.next() => {
                if event.frame.parent_id.is_some() { continue; }
                // A link or redirect into TUIC's own interface: leave before its
                // scripts mount terminals. Typed and agent URLs never get here.
                // DEFERRED (2026-11-30) — an iframe of the interface is not caught;
                // it needs Fetch interception, which the CDP handler also consumes.
                if super::self_origin::is_self(&event.frame.url, &super::self_origin::ports(&state)) {
                    let _ = page.execute(NavigateParams::new("about:blank")).await;
                    events::emit(&state, id, &BrowserEvent::Notice {
                        message: super::self_origin::MESSAGE.to_owned(),
                    });
                    continue;
                }
                // A new document: refs of the old page must never act on it.
                pages.agent.invalidate();
                true
            }
            Some(_) = started.next() => true,
            Some(_) = loaded.next() => false,
            else => break,
        };
        events::emit(&state, id, &navigated(&page, loading).await);
    }
    events::emit(
        &state,
        id,
        &BrowserEvent::Closed {
            reason: Some("target gone".into()),
        },
    );
}

/// The page's current viewport in CSS pixels.
async fn size_of(page: &Page) -> (u32, u32) {
    page.execute(GetLayoutMetricsParams::default())
        .await
        .map_or((0, 0), |m| {
            let v = &m.result.css_layout_viewport;
            (v.client_width.max(0) as u32, v.client_height.max(0) as u32)
        })
}
