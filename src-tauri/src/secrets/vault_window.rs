//! The person's side of the vault: a read-only list for Settings and the private
//! native window, the only place that adds, replaces or deletes.
use super::vault::{self, Change, Source};
use super::vault_uses::LastUses;
use super::*;
use crate::AppState;
use std::sync::Arc;

#[derive(Serialize)]
struct KeyView {
    name: String,
    /// `damaged` for a key that cannot be read.
    source: &'static str,
    saved_ms: Option<i64>,
}

/// The window's whole state. It never holds a value or a 1Password reference.
#[derive(Serialize)]
pub(crate) struct View {
    keys: Vec<KeyView>,
}

/// One row of Settings > Vault.
#[derive(Serialize)]
pub(crate) struct Row {
    name: String,
    /// The key cannot be read. `None` in both times.
    damaged: bool,
    created_ms: Option<i64>,
    last_use_ms: Option<i64>,
}

#[derive(Serialize)]
pub(crate) struct Overview {
    readable: bool,
    keys: Vec<Row>,
}

fn view() -> Result<View, String> {
    let keys = vault::load_all()
        .map_err(|_| "The vault cannot be read")?
        .into_iter()
        .map(|(name, entry)| KeyView {
            name,
            source: match entry.as_ref().map(|entry| &entry.source) {
                Some(Source::Value { .. }) => "value",
                Some(Source::OnePassword { .. }) => "one_password",
                None => "damaged",
            },
            saved_ms: entry.map(|entry| entry.saved_ms),
        })
        .collect();
    Ok(View { keys })
}

/// The list in Settings: names and the last use.
pub(crate) fn overview(state: &AppState) -> Overview {
    blocking(|| {
        let Ok(entries) = vault::load_all() else {
            return Overview {
                readable: false,
                keys: Vec::new(),
            };
        };
        let path = state.data_dir.join(crate::db::TUIC_DB);
        let uses = LastUses::read(&path).unwrap_or_else(|error| {
            tracing::warn!(source = "secrets", %error, "Register of key uses cannot be read");
            LastUses::default()
        });
        let keys = entries
            .into_iter()
            .map(|(name, entry)| Row {
                damaged: entry.is_none(),
                created_ms: entry.as_ref().map(|entry| entry.created_ms),
                last_use_ms: entry.and_then(|entry| uses.key(&name, entry.created_ms)),
                name,
            })
            .collect();
        Overview {
            readable: true,
            keys,
        }
    })
}

/// Show the private window; returns when the person closes it.
pub(crate) async fn open(state: &Arc<AppState>, add: bool) -> Result<Status, String> {
    forms::ask_with_sink(state, Form::vault(add), Some(Sink::Vault)).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn vault_overview(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Overview, String> {
    Ok(overview(&state))
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn vault_open(
    state: tauri::State<'_, Arc<AppState>>,
    add: bool,
) -> Result<Status, String> {
    open(state.inner(), add).await
}

/// One change from the private window. Tauri supplies the window, so no other
/// webview and no HTTP client can call it.
#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn vault_change(
    state: tauri::State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    nonce: String,
    change: Change,
) -> Result<View, String> {
    let nonce = Zeroizing::new(nonce);
    change_native(&state, window.label(), &nonce, change)
}

#[cfg(any(feature = "desktop", test))]
pub(super) fn change_native(
    state: &AppState,
    label: &str,
    nonce: &str,
    change: Change,
) -> Result<View, String> {
    {
        let inner = state.secrets.inner.lock();
        let pending = inner
            .pending
            .as_ref()
            .filter(|pending| matches!(pending.sink, Some(Sink::Vault)))
            .ok_or("The vault window is not open")?;
        if label != format!("secret-{}", pending.form.id)
            || !state.secrets.has_window(label)
            || pending.form.nonce != nonce
        {
            return Err("Vault changes require the private native window".into());
        }
    }
    blocking(|| {
        if let Some(name) = vault::apply(change)? {
            // A value typed earlier under this name must not be used in its place.
            state.secrets.remove(&[name]);
        }
        view()
    })
}
