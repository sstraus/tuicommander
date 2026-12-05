//! `<input type=file>`: the browser would open a native chooser that headless
//! cannot show, so the dialog is intercepted, the UI picks files with the
//! native dialog, and the paths are set with `DOM.setFileInputFiles`.
use super::events::{self, BrowserEvent};
use super::page_state::PageState;
use crate::AppState;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::dom::SetFileInputFilesParams;
use chromiumoxide::cdp::browser_protocol::page::{
    EventFileChooserOpened, FileChooserOpenedMode, SetInterceptFileChooserDialogParams,
};
use futures_util::StreamExt;
use std::path::Path;
use std::sync::Arc;

/// Only existing regular files may be handed to a page.
pub(crate) fn validate(paths: &[String], is_file: impl Fn(&Path) -> bool) -> Result<(), String> {
    match paths.iter().find(|p| !is_file(Path::new(p))) {
        Some(bad) => Err(format!("not a readable file: {bad}")),
        None => Ok(()),
    }
}

pub(crate) async fn listen(state: Arc<AppState>, tab_id: u64, page: Page, pages: Arc<PageState>) {
    let Ok(mut opened) = page.event_listener::<EventFileChooserOpened>().await else {
        return;
    };
    if page
        .execute(SetInterceptFileChooserDialogParams::new(true))
        .await
        .is_err()
    {
        return;
    }
    while let Some(chooser) = opened.next().await {
        let Some(node) = chooser.backend_node_id else {
            continue;
        };
        let id = pages.chooser.open(node);
        let multiple = chooser.mode == FileChooserOpenedMode::SelectMultiple;
        events::emit(&state, tab_id, &BrowserEvent::FileChooser { id, multiple });
    }
}

/// `paths` `None` or empty: the user cancelled, the input stays untouched.
pub(crate) async fn reply(
    page: &Page,
    pages: &PageState,
    id: &str,
    paths: Option<Vec<String>>,
) -> Result<(), String> {
    let node = pages
        .chooser
        .take(id)
        .ok_or_else(|| format!("no open file chooser {id}"))?;
    let Some(paths) = paths.filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    validate(&paths, Path::is_file)?;
    let params = SetFileInputFilesParams::builder()
        .files(paths)
        .backend_node_id(node)
        .build()
        .map_err(|e| e.to_string())?;
    page.execute(params)
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a caller handing the page a path that is not a user-picked, existing file
    // (a directory, a missing file) and the page reading whatever is there.
    #[test]
    fn only_existing_files_are_accepted() {
        let exists = |p: &Path| p == Path::new("/home/u/a.txt");
        assert!(validate(&["/home/u/a.txt".into()], exists).is_ok());
        assert!(validate(&["/home/u/a.txt".into(), "/etc".into()], exists).is_err());
        assert!(validate(&[], exists).is_ok());
    }
}
