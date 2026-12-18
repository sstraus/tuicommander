use super::*;
use tauri::{State, Window};

#[tauri::command]
pub(crate) async fn list_custom_mods(state: State<'_, Arc<AppState>>) -> Result<ModList, String> {
    list(&state).await
}

#[tauri::command]
pub(crate) async fn read_custom_mod(id: String, sha256: String) -> Result<Option<String>, String> {
    source(id, sha256).await
}

#[tauri::command]
pub(crate) async fn review_custom_mod(id: String, sha256: String) -> Result<Review, String> {
    review(id, sha256).await
}

#[tauri::command]
pub(crate) async fn set_custom_mod_enabled(
    state: State<'_, Arc<AppState>>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    set_enabled(Arc::clone(&state), id, enabled).await
}

#[tauri::command]
pub(crate) async fn request_custom_mod_approval(
    window: Window,
    state: State<'_, Arc<AppState>>,
    id: String,
    sha256: String,
) -> Result<bool, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    review(id.clone(), sha256.clone()).await?;
    let name = id.strip_prefix(PREFIX).ok_or("Invalid custom mod ID")?;
    let (respond, answer) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .message(format!(
            "Run {name} with full access to the plugin host?\n\nSHA-256: {}",
            &sha256[..12]
        ))
        .title("Approve custom mod")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Approve".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            let _ = respond.send(confirmed);
        });
    if !answer.await.unwrap_or(false) {
        return Ok(false);
    }
    let state = Arc::clone(&state);
    crate::fs::spawn_blocking_fs(move || {
        save_approval(&database()?, &dir(), &id, &sha256)?;
        emit_changed(&state, ModChange::default());
        Ok(true)
    })
    .await
}

#[tauri::command]
pub(crate) async fn report_custom_mod_status(
    state: State<'_, Arc<AppState>>,
    statuses: Vec<super::RuntimeStatus>,
) -> Result<(), String> {
    *state.custom_mod_status.write() = statuses
        .into_iter()
        .map(|status| (status.id.clone(), status))
        .collect();
    Ok(())
}
