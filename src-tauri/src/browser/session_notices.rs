//! Browser-level CDP events that no single page owns: popups (`Target`) and
//! downloads (`Browser`). The session forwards them on broadcast channels; each
//! tab picks the ones that belong to it.
use chromiumoxide::cdp::browser_protocol::browser::{
    DownloadProgressState, EventDownloadProgress, EventDownloadWillBegin,
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::target::EventTargetCreated;
use chromiumoxide::{Browser, Page};
use futures_util::StreamExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;

/// A page opened by another page (`window.open`, `target=_blank`).
#[derive(Clone)]
pub(crate) struct Popup {
    /// Target id of the opener.
    pub opener: String,
    pub url: String,
    pub page: Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadState {
    InProgress,
    Completed,
    Canceled,
}

#[derive(Debug, Clone)]
pub(crate) enum DownloadNotice {
    Begin {
        frame_id: String,
        guid: String,
        filename: String,
    },
    Progress {
        guid: String,
        received: u64,
        total: u64,
        state: DownloadState,
    },
}

pub(crate) struct Notices {
    pub popups: broadcast::Sender<Popup>,
    pub downloads: broadcast::Sender<DownloadNotice>,
    pub tasks: Vec<JoinHandle<()>>,
}

/// Downloads go to `dir` under their GUID (`allowAndName`); the tab renames them.
pub(crate) async fn start(browser: Arc<Mutex<Browser>>, dir: &Path) -> Result<Notices, String> {
    let (popups, _) = broadcast::channel(16);
    let (downloads, _) = broadcast::channel(64);
    let (mut created, mut begin, mut progress) = {
        let browser = browser.lock().await;
        let behavior = SetDownloadBehaviorParams::builder()
            .behavior(SetDownloadBehaviorBehavior::AllowAndName)
            .download_path(dir.to_string_lossy().into_owned())
            .events_enabled(true)
            .build()
            .map_err(|e| e.to_string())?;
        browser.execute(behavior).await.map_err(|e| e.to_string())?;
        (
            browser
                .event_listener::<EventTargetCreated>()
                .await
                .map_err(|e| e.to_string())?,
            browser
                .event_listener::<EventDownloadWillBegin>()
                .await
                .map_err(|e| e.to_string())?,
            browser
                .event_listener::<EventDownloadProgress>()
                .await
                .map_err(|e| e.to_string())?,
        )
    };
    let popup_tx = popups.clone();
    let popup_task = tokio::spawn(async move {
        while let Some(event) = created.next().await {
            let info = &event.target_info;
            tracing::debug!(target_type = %info.r#type, opener = ?info.opener_id, url = %info.url, "browser: target created");
            let Some(opener) = info.opener_id.as_ref().filter(|_| info.r#type == "page") else {
                continue;
            };
            // chromey registers the target a moment after the event: retry briefly.
            let page = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let found = browser.lock().await.get_page(info.target_id.clone()).await;
                    if found.is_ok() {
                        return found;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await;
            if let Ok(Ok(page)) = page {
                let _ = popup_tx.send(Popup {
                    opener: opener.inner().clone(),
                    url: info.url.clone(),
                    page,
                });
            }
        }
    });
    let download_tx = downloads.clone();
    let download_task = tokio::spawn(async move {
        loop {
            let notice = tokio::select! {
                Some(e) = begin.next() => DownloadNotice::Begin {
                    frame_id: e.frame_id.inner().clone(),
                    guid: e.guid.clone(),
                    filename: e.suggested_filename.clone(),
                },
                Some(e) = progress.next() => DownloadNotice::Progress {
                    guid: e.guid.clone(),
                    received: e.received_bytes as u64,
                    total: e.total_bytes as u64,
                    state: match e.state {
                        DownloadProgressState::Completed => DownloadState::Completed,
                        DownloadProgressState::Canceled => DownloadState::Canceled,
                        _ => DownloadState::InProgress,
                    },
                },
                else => break,
            };
            let _ = download_tx.send(notice);
        }
    });
    Ok(Notices {
        popups,
        downloads,
        tasks: vec![popup_task, download_task],
    })
}
