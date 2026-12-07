//! The consented Chrome for Testing download: manifest, streamed archive,
//! extraction, atomic promotion. Every request goes through the provider
//! gateway (`Direct`), so the budget and metrics apply.
use super::cft;
use crate::provider_gateway::contracts::Origin;
use crate::provider_gateway::direct::{self, Direct};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tuic_gateway::model::Provider;

/// The budget the download spends: it belongs to no account.
const ACCOUNT: &str = "chrome-for-testing";
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Claims the single download slot; `None` when one is already running.
pub(crate) fn claim() -> Option<Slot> {
    (!RUNNING.swap(true, Ordering::SeqCst)).then_some(Slot)
}

pub(crate) struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// What the UI is told: `downloading` (with bytes), `extracting`, `completed`, `failed`.
pub(crate) struct Update {
    pub state: &'static str,
    pub received: u64,
    pub total: u64,
    pub message: Option<String>,
}

fn update(state: &'static str, received: u64, total: u64) -> Update {
    Update {
        state,
        received,
        total,
        message: None,
    }
}

pub(crate) async fn run(emit: impl Fn(Update)) -> Result<(), String> {
    let key = cft::platform_key()?;
    let manifest = Direct::new(
        Origin::interactive("browser_cft.manifest"),
        Provider::Generic,
        ACCOUNT,
    )
    .limited_redirects()
    .timeout(Duration::from_secs(30))
    .send(direct::builder(reqwest::Method::GET, cft::MANIFEST_URL))
    .await
    .map_err(|e| format!("Chrome for Testing list unavailable: {e}"))?;
    if !manifest.status().is_success() {
        return Err(format!(
            "Chrome for Testing list: HTTP {}",
            manifest.status()
        ));
    }
    let text = manifest.text().await.map_err(|e| e.to_string())?;
    let pick = cft::pick(&text, key)?;

    let root = cft::root();
    let partial = cft::new_partial(&root, &pick.version).map_err(|e| e.to_string())?;
    let outcome = fetch_and_install(&root, &partial, &pick, key, &emit).await;
    // Whatever happened, the scratch directory is never current.
    let _ = std::fs::remove_dir_all(&partial);
    outcome
}

async fn fetch_and_install(
    root: &std::path::Path,
    partial: &std::path::Path,
    pick: &cft::Pick,
    key: &str,
    emit: &impl Fn(Update),
) -> Result<(), String> {
    let mut response = Direct::new(
        Origin::interactive("browser_cft.download"),
        Provider::Generic,
        ACCOUNT,
    )
    .limited_redirects()
    .timeout(ARCHIVE_TIMEOUT)
    .stream(direct::builder(reqwest::Method::GET, &pick.url))
    .await
    .map_err(|e| format!("Download failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("Download failed: HTTP {}", response.status()));
    }
    let total = response.content_length().unwrap_or(0);
    let archive_path = partial.join("archive.zip");
    let mut file = std::fs::File::create(&archive_path).map_err(|e| e.to_string())?;
    let (mut received, mut last) = (0u64, Instant::now());
    emit(update("downloading", 0, total));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Download failed: {e}"))?
    {
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        received += chunk.len() as u64;
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            emit(update("downloading", received, total));
        }
    }
    if total > 0 && received != total {
        return Err(format!("Download incomplete: {received} of {total} bytes"));
    }
    drop(file);
    emit(update("extracting", received, total));
    let (dest, archive) = (partial.join("extracted"), archive_path);
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
        cft::extract_zip(file, &dest)
    })
    .await
    .map_err(|e| e.to_string())??;
    cft::promote(root, partial, &pick.version, key)
}
