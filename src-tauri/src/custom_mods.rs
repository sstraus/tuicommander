//! Local desktop mods. Only the native approval command can write an approval.

use crate::{AppState, config, db, state::AppEvent};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) const SCHEMA: &str = "CREATE TABLE custom_mod_approvals (
    id TEXT PRIMARY KEY NOT NULL,
    sha256 TEXT NOT NULL,
    source TEXT NOT NULL,
    approved_at INTEGER NOT NULL
) WITHOUT ROWID;";
const PREFIX: &str = "custom:";
pub(crate) const CHANGED: &str = "custom-mods-changed";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModFile {
    id: String,
    name: String,
    kind: &'static str,
    enabled: bool,
    sha256: Option<String>,
    pending_approval: bool,
    error: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct ModList {
    path: PathBuf,
    mods: Vec<ModFile>,
}

struct Content {
    sha256: String,
    source: String,
}

fn kind(name: &str) -> Option<&'static str> {
    if name.starts_with('.')
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    match Path::new(name).extension()?.to_str()? {
        "js" => Some("js"),
        "css" => Some("css"),
        _ => None,
    }
}

fn dir() -> PathBuf {
    config::config_dir().join("custom")
}

fn database() -> Result<Connection, String> {
    db::open_with(&db::path(db::TUIC_DB), &db::TUIC_SCHEMA)
}

fn read(dir: &Path, id: &str) -> Result<Option<Content>, String> {
    let name = id
        .strip_prefix(PREFIX)
        .filter(|name| kind(name).is_some())
        .ok_or_else(|| "Invalid custom mod ID".to_owned())?;
    let path = dir.join(name);
    // Use the same bytes for the hash and the source. Never authorize a second read.
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let sha256 = hex::encode(Sha256::digest(source.as_bytes()));
    Ok(Some(Content { sha256, source }))
}

fn approved(db: &Connection, id: &str) -> Result<Option<Content>, String> {
    db.query_row(
        "SELECT sha256, source FROM custom_mod_approvals WHERE id = ?1",
        [id],
        |r| {
            Ok(Content {
                sha256: r.get(0)?,
                source: r.get(1)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

#[cfg(any(feature = "desktop", test))]
fn save_approval(db: &Connection, dir: &Path, id: &str, hash: &str) -> Result<(), String> {
    let content = read(dir, id)?
        .filter(|c| c.sha256 == hash)
        .ok_or_else(|| "Custom mod changed before approval; review the new version".to_owned())?;
    db.execute("INSERT INTO custom_mod_approvals (id, sha256, source, approved_at)
                VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET
                sha256 = excluded.sha256, source = excluded.source, approved_at = excluded.approved_at",
        params![id, content.sha256, content.source, db::retention::now_ms()])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn scan(db: &mut Connection, dir: &Path, disabled: &[String]) -> Result<Vec<ModFile>, String> {
    // Serialize pruning and approval writes, so a stale directory snapshot
    // cannot delete an approval written while the scan was in progress.
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(kind) = kind(&name) else { continue };
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let id = format!("{PREFIX}{name}");
        let (sha256, error) = match read(dir, &id) {
            Ok(Some(content)) => (Some(content.sha256), None),
            Ok(None) => continue,
            Err(e) => (None, Some(e)),
        };
        let previous = approved(&tx, &id)?;
        let pending_approval = sha256.is_some() && previous.map(|p| p.sha256) != sha256;
        files.insert(
            id.clone(),
            ModFile {
                enabled: !disabled.contains(&id),
                id,
                name,
                kind,
                sha256,
                pending_approval,
                error,
            },
        );
    }
    let ids = {
        let mut stmt = tx
            .prepare("SELECT id FROM custom_mod_approvals")
            .map_err(|e| e.to_string())?;
        stmt.query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    for id in ids {
        if !files.contains_key(&id) {
            tx.execute("DELETE FROM custom_mod_approvals WHERE id = ?1", [&id])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(files.into_values().collect())
}

#[derive(Serialize)]
pub(crate) struct Review {
    text: String,
}

pub(crate) async fn list(state: &AppState) -> Result<ModList, String> {
    let disabled = state.config.read().disabled_custom_mods.clone();
    crate::fs::spawn_blocking_fs(move || {
        let path = dir();
        let mods = scan(&mut database()?, &path, &disabled)?;
        Ok(ModList { path, mods })
    })
    .await
}

pub(crate) async fn review(id: String, sha256: String) -> Result<Review, String> {
    crate::fs::spawn_blocking_fs(move || {
        let content = read(&dir(), &id)?
            .filter(|c| c.sha256 == sha256)
            .ok_or_else(|| "Custom mod version no longer exists".to_owned())?;
        let text = match approved(&database()?, &id)? {
            Some(before) => similar::TextDiff::from_lines(&before.source, &content.source)
                .unified_diff()
                .header("Approved", "Current")
                .to_string(),
            None => content.source,
        };
        Ok(Review { text })
    })
    .await
}

pub(crate) async fn source(id: String, sha256: String) -> Result<Option<String>, String> {
    crate::fs::spawn_blocking_fs(move || {
        let db = database()?;
        let content = read(&dir(), &id)?.filter(|c| c.sha256 == sha256);
        let approval = approved(&db, &id)?;
        Ok(content
            .filter(|content| approval.is_some_and(|p| p.sha256 == content.sha256))
            .map(|c| c.source))
    })
    .await
}

pub(crate) async fn set_enabled(
    state: Arc<AppState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    crate::fs::spawn_blocking_fs(move || {
        if id
            .strip_prefix(PREFIX)
            .is_none_or(|name| kind(name).is_none())
        {
            return Err("Invalid custom mod ID".into());
        }
        config::commit_config_change(&state, |previous| {
            let mut next = previous.clone();
            next.disabled_custom_mods.retain(|entry| entry != &id);
            if !enabled {
                next.disabled_custom_mods.push(id.clone());
            }
            Ok(next)
        })?;
        emit_changed(&state, ModChange::default());
        Ok(())
    })
    .await
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ModChange {
    /// A manual reload retries the matching approved version, including a failed load.
    pub(crate) reload: Option<String>,
}

pub(crate) fn emit_changed(state: &AppState, change: ModChange) {
    #[cfg(feature = "desktop")]
    if let Some(app) = state.app_handle.read().as_ref() {
        use tauri::Emitter;
        let _ = app.emit(CHANGED, &change);
    }
    let _ = state.event_bus.send(AppEvent::CustomModsChanged(change));
}

#[cfg(feature = "desktop")]
pub(crate) fn start_watcher(state: &Arc<AppState>) {
    let state = Arc::downgrade(state);
    std::thread::spawn(move || {
        use notify::{RecursiveMode, Watcher};
        use std::{sync::mpsc, time::Duration};
        let run = || -> Result<(), String> {
            let path = dir();
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            let (send, recv) = mpsc::channel();
            let mut watcher = notify::recommended_watcher(send).map_err(|e| e.to_string())?;
            watcher
                .watch(&path, RecursiveMode::NonRecursive)
                .map_err(|e| e.to_string())?;
            // Reconcile deletes even when the WebView is not running. Ignore read
            // access notifications so the scan does not trigger itself.
            let mut db = database()?;
            loop {
                let Some(state) = state.upgrade() else {
                    return Ok(());
                };
                if let Err(error) = scan(&mut db, &path, &[]) {
                    tracing::warn!(source = "custom-mods", %error, "Cannot scan custom mods");
                }
                emit_changed(&state, ModChange::default());
                drop(state);
                loop {
                    let event = recv.recv().map_err(|e| e.to_string())?;
                    if !event.is_ok_and(|event| matches!(event.kind, notify::EventKind::Access(_)))
                    {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        if let Err(error) = run() {
            tracing::warn!(source = "custom-mods", %error, "Custom mods watcher stopped");
        }
    });
}

#[cfg(feature = "desktop")]
pub(crate) mod ipc;

#[derive(serde::Deserialize, Serialize)]
pub(crate) struct RuntimeStatus {
    id: String,
    loaded: bool,
    error: Option<String>,
}

pub(crate) async fn mcp(state: &AppState, args: &serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    let id = args["id"].as_str();
    match args["action"].as_str() {
        Some("guide") => json!({"path": dir(), "guide": concat!(
            "Write a top-level .js or .css file. JS default-exports (host, signal) => cleanup; ",
            "see plugin_dev_guide for host methods. CSS is injected as a stylesheet. ",
            "New bytes run only after native approval; list shows pending_approval. ",
            "Use the full ID custom:<filename> for logs or single-mod reload."
        )}),
        Some("list") => match list(state).await {
            Ok(list) => {
                let runtime = state.custom_mod_status.read();
                json!({"path": list.path, "mods": list.mods.iter().map(|file| {
                    let status = runtime.get(&file.id);
                    json!({"id": file.id, "kind": file.kind, "enabled": file.enabled,
                        "pending_approval": file.pending_approval,
                        "loaded": file.enabled && status.is_some_and(|s| s.loaded),
                        "error": file.error.as_ref().or_else(|| status.and_then(|s| s.error.as_ref()))})
                }).collect::<Vec<_>>()})
            }
            Err(error) => json!({"error": error}),
        },
        Some("logs") => {
            let Some(id) = id else {
                return json!({"error": "logs requires id"});
            };
            let prefix = format!("[{id}] ");
            let entries = state
                .log_buffer
                .lock()
                .get_entries(0)
                .into_iter()
                .filter(|entry| entry.source == "plugin" && entry.message.starts_with(&prefix))
                .collect::<Vec<_>>();
            json!({"logs": entries})
        }
        Some("reload") => {
            emit_changed(
                state,
                ModChange {
                    reload: Some(id.unwrap_or("*").to_owned()),
                },
            );
            json!({"requested": true})
        }
        _ => json!({"error": "Expected guide, list, logs or reload"}),
    }
}

#[cfg(test)]
#[test]
fn approval_does_not_follow_edits_or_survive_deletion() {
    let scratch = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let dir = scratch.path();
    let path = dir.join("sample.js");
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA).unwrap();
    fs::write(&path, "abc").unwrap();
    fs::write(dir.join(".hidden.css"), "").unwrap();
    fs::write(dir.join("notes.txt"), "").unwrap();
    fs::create_dir(dir.join("not-a-file.js")).unwrap();
    fs::write(dir.join("not-a-file.js").join("nested.js"), "").unwrap();
    let id = "custom:sample.js";
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let files = scan(&mut db, dir, &[]).unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].pending_approval);
    save_approval(&db, dir, id, hash).unwrap();
    let files = scan(&mut db, dir, &[id.into()]).unwrap();
    assert!(!files[0].pending_approval);
    assert!(!files[0].enabled);
    fs::write(&path, "changed").unwrap();
    assert!(save_approval(&db, dir, id, hash).is_err());
    assert_eq!(approved(&db, id).unwrap().unwrap().source, "abc");
    assert!(scan(&mut db, dir, &[]).unwrap()[0].pending_approval);
    fs::remove_file(&path).unwrap();
    assert!(scan(&mut db, dir, &[]).unwrap().is_empty());
    fs::write(&path, "abc").unwrap();
    assert!(scan(&mut db, dir, &[]).unwrap()[0].pending_approval);
}
