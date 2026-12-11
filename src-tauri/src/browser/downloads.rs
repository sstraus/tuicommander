//! Downloads: the browser writes each file under its GUID in the OS Downloads
//! folder; the tab renames it to a safe, unique name and reports progress.
use super::events::BrowserEvent;
use super::session_notices::{DownloadNotice, DownloadState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) fn downloads_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
}

/// The final file name: the suggested name stripped of any directory part and
/// of characters a file system rejects, made unique with `name (n).ext`.
pub(crate) fn final_path(dir: &Path, suggested: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let base = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_control() || ":*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    let clean = if clean.is_empty() { "download" } else { clean };
    let first = dir.join(clean);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (clean, String::new()),
    };
    (1..=i32::MAX)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|candidate| !exists(candidate))
        .expect("an unused name exists")
}

/// One tab's downloads: remembers the file name of each GUID it started.
#[derive(Default)]
pub(crate) struct Tracker {
    names: HashMap<String, String>,
}

impl Tracker {
    /// `None` for a GUID this tab did not start. On completion the file is
    /// moved from `dir/<guid>` to its final name.
    pub(crate) fn apply(
        &mut self,
        notice: &DownloadNotice,
        dir: &Path,
        rename: impl Fn(&Path, &Path) -> bool,
        exists: impl Fn(&Path) -> bool,
    ) -> Option<BrowserEvent> {
        match notice {
            DownloadNotice::Begin { guid, filename, .. } => {
                self.names.insert(guid.clone(), filename.clone());
                Some(event(guid, "started", filename, 0, 0, None))
            }
            DownloadNotice::Progress {
                guid,
                received,
                total,
                state,
            } => {
                let filename = self.names.get(guid)?.clone();
                let (name, path) = match state {
                    DownloadState::InProgress => ("progress", None),
                    DownloadState::Canceled => ("canceled", None),
                    DownloadState::Completed => {
                        let target = final_path(dir, &filename, &exists);
                        let moved = rename(&dir.join(guid), &target);
                        // `/` spelling, like every other path string TUIC hands out.
                        let spelled = |path: &Path| {
                            tuic_core::path_spelling::portable_spelling(&path.to_string_lossy())
                        };
                        let path = moved.then(|| spelled(&target));
                        ("completed", path.or_else(|| Some(spelled(&dir.join(guid)))))
                    }
                };
                if *state != DownloadState::InProgress {
                    self.names.remove(guid);
                }
                Some(event(guid, name, &filename, *received, *total, path))
            }
        }
    }
}

fn event(
    id: &str,
    state: &str,
    filename: &str,
    received: u64,
    total: u64,
    path: Option<String>,
) -> BrowserEvent {
    BrowserEvent::Download {
        id: id.to_string(),
        state: state.to_string(),
        filename: filename.to_string(),
        received,
        total,
        path,
    }
}

/// Reports this tab's downloads (those that began in its main frame).
pub(crate) async fn listen(
    state: std::sync::Arc<crate::AppState>,
    tab_id: u64,
    page: chromiumoxide::Page,
    mut notices: tokio::sync::broadcast::Receiver<DownloadNotice>,
) {
    let dir = downloads_dir();
    let mut tracker = Tracker::default();
    let own_frame = page
        .mainframe()
        .await
        .ok()
        .flatten()
        .map(|f| f.inner().clone());
    loop {
        let Ok(notice) = notices.recv().await else {
            if matches!(
                notices.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Closed)
            ) {
                break;
            }
            continue;
        };
        if let DownloadNotice::Begin { frame_id, .. } = &notice
            && Some(frame_id) != own_frame.as_ref()
        {
            continue;
        }
        let rename = |from: &Path, to: &Path| std::fs::rename(from, to).is_ok();
        if let Some(event) = tracker.apply(&notice, &dir, rename, Path::exists) {
            super::events::emit(&state, tab_id, &event);
        }
    }
}

#[cfg(test)]
#[path = "downloads_tests.rs"]
mod tests;
