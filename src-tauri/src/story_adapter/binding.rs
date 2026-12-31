//! Which story backend a project uses, and the running adapter for it.
//!
//! Trust rule: TUIC starts only commands in its own legacy settings or an
//! installed Wiz connector pinned by human approval in story-connectors.json.
//! Repository markers select approved code; repository files never name code.
//!
//! ```json
//! {"/abs/project": {"command": "node", "args": ["/abs/adapter.mjs"]}}
//! ```

use super::selection::BackendStatus;
use super::{AdapterCommand, ExternalBackend, lock};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

pub(crate) const SETTINGS_FILE: &str = "story-backends.json";

#[derive(Deserialize)]
struct Setting {
    backend: Option<String>,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
}

struct Bound {
    command: AdapterCommand,
    generation: Option<String>,
    backend: Arc<ExternalBackend>,
}

static BOUND: LazyLock<Mutex<HashMap<PathBuf, Bound>>> = LazyLock::new(Default::default);

/// The adapter command the settings bind to `project`, if any. A settings file
/// that cannot be read or parsed is an error, never "native": a broken binding
/// must not silently show the SQLite stories instead.
fn configured(project: &Path) -> Result<Option<Setting>, String> {
    let path = crate::config::config_dir().join(SETTINGS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "story backend unavailable: {}: {error}",
                path.display()
            ));
        }
    };
    let settings: HashMap<PathBuf, Setting> = serde_json::from_str(&text)
        .map_err(|error| format!("story backend unavailable: {}: {error}", path.display()))?;
    let mut matching = settings.into_iter().filter(|(key, _)| {
        tuic_ipc::paths::canonicalize_verbatim(key).is_ok_and(|key| key == project)
    });
    let setting = matching.next().map(|(_, setting)| setting);
    if matching.next().is_some() {
        return Err("story backend unavailable: duplicate project overrides".into());
    }
    Ok(setting)
}

// DEFERRED (2026-11-18) — workflow consumers resolve the current project backend;
// the neutral run engine has no persisted backend pin.
fn selected(project: &Path) -> Result<(BackendStatus, Option<AdapterCommand>), String> {
    let Some(setting) = configured(project)? else {
        // Marker detection is passive. Unmarked native projects need no retention reason.
        let Some(config) = super::selection::detection_config(project)? else {
            return Ok((BackendStatus::native(false), None));
        };
        // Selection owns native continuity for an unapproved detected connector.
        return super::selection::automatic_detected(project, &config);
    };
    match (setting.backend.as_deref(), setting.command) {
        (Some("native"), None) if setting.args.is_empty() => {
            Ok((BackendStatus::native(true), None))
        }
        (Some("wiz-stories"), None) if setting.args.is_empty() => {
            super::selection::automatic(project, true)
        }
        (None, Some(program)) if !program.trim().is_empty() => {
            Ok(legacy_command(program, setting.args))
        }
        _ => Err("story backend unavailable: invalid explicit backend binding".into()),
    }
}

fn legacy_command(program: String, args: Vec<String>) -> (BackendStatus, Option<AdapterCommand>) {
    (
        BackendStatus {
            backend: "external".into(),
            label: "External connector".into(),
            provenance: "explicit".into(),
            reason: "Legacy command binding".into(),
            availability: "available".into(),
            installation: None,
            version: None,
            error: None,
            generation: Some(serde_json::json!([program, args]).to_string()),
        },
        Some(AdapterCommand { program, args }),
    )
}

/// Status remains readable when approval or initialization fails.
pub(crate) fn status(project: &Path) -> BackendStatus {
    let (mut status, command) = match selected(project) {
        Ok(selection) => selection,
        Err(error) => {
            return BackendStatus {
                backend: "unknown".into(),
                label: "Story backend".into(),
                provenance: "explicit".into(),
                reason: "Invalid backend configuration".into(),
                availability: "unavailable".into(),
                installation: None,
                version: None,
                error: Some(error),
                generation: None,
            };
        }
    };
    if status.backend == "native"
        && let Err(error) = external_for(project)
    {
        status.unavailable(error);
    }
    if command.is_some() {
        match external_for(project).and_then(|backend| {
            backend
                .ok_or_else(|| "Story backend changed during status lookup; refresh".to_string())?
                .info()
                .map_err(|e| e.to_string())
        }) {
            Ok(info) => {
                if status.backend == "external:wiz-stories" && info.adapter.id != "wiz-stories" {
                    status.unavailable(
                        "Installed Wiz connector returned a different adapter identity".into(),
                    );
                } else {
                    status.label = if info.adapter.id == "wiz-stories" {
                        "Wiz".into()
                    } else {
                        format!("External: {}", info.adapter.id)
                    };
                    status.backend = format!("external:{}", info.adapter.id);
                    status.version = Some(info.adapter.version);
                }
            }
            Err(error) => status.unavailable(error),
        }
    }
    status
}

/// Whether the settings bind a canonical project path to the native store. Never
/// starts an adapter; an invalid or unavailable binding is not native.
pub(crate) fn is_native(project: &Path) -> bool {
    selected(project).is_ok_and(|(status, _)| status.backend == "native")
}

/// The external backend of a canonical project path, or `None` for the native store.
pub(crate) fn external_for(project: &Path) -> Result<Option<Arc<ExternalBackend>>, String> {
    let (status, command) = selected(project)?;
    if status.backend != "native" && command.is_none() {
        return Err(format!(
            "story backend unavailable: {}",
            status.error.as_deref().unwrap_or(&status.reason)
        ));
    }
    let Some(command) = command else {
        if let Some(old) = lock(&BOUND).remove(project) {
            old.backend.shutdown();
        }
        return Ok(None);
    };
    let existing = lock(&BOUND).get(project).map(|entry| {
        (
            entry.command.clone(),
            entry.generation.clone(),
            Arc::clone(&entry.backend),
        )
    });
    if let Some((previous, generation, backend)) = existing
        && previous == command
        && generation == status.generation
    {
        return checked_backend(&status, backend);
    }
    let mut bound = lock(&BOUND);
    if let Some(existing) = bound.get(project) {
        if existing.command == command && existing.generation == status.generation {
            let backend = Arc::clone(&existing.backend);
            drop(bound);
            return checked_backend(&status, backend);
        }
        // The settings name a different command: stop the old adapter.
        existing.backend.shutdown();
    }
    let backend = Arc::new(ExternalBackend::new(command.clone(), project));
    bound.insert(
        project.to_path_buf(),
        Bound {
            command,
            generation: status.generation.clone(),
            backend: Arc::clone(&backend),
        },
    );
    drop(bound);
    checked_backend(&status, backend)
}

fn checked_backend(
    status: &BackendStatus,
    backend: Arc<ExternalBackend>,
) -> Result<Option<Arc<ExternalBackend>>, String> {
    if status.backend == "external:wiz-stories" {
        let info = backend.info().map_err(|e| e.to_string())?;
        if info.adapter.id != "wiz-stories"
            || status.version.as_deref() != Some(&info.adapter.version)
        {
            return Err("story backend unavailable: Wiz connector identity/version differs from approved installation".into());
        }
    }
    Ok(Some(backend))
}

/// Human-only shared action calls this after authenticating the caller.
pub(crate) fn set_override(project: &Path, backend: &str) -> Result<(), String> {
    if !matches!(backend, "automatic" | "native" | "wiz-stories") {
        return Err("Invalid backend override".into());
    }
    let path = crate::config::config_dir().join(SETTINGS_FILE);
    let mut settings: serde_json::Map<String, serde_json::Value> = match std::fs::read(&path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid backend settings: {e}"))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(e.to_string()),
    };
    settings.retain(|key, _| {
        !tuic_ipc::paths::canonicalize_verbatim(key).is_ok_and(|key| key == project)
    });
    if backend != "automatic" {
        settings.insert(
            project.to_string_lossy().into_owned(),
            serde_json::json!({"backend":backend}),
        );
    }
    crate::fs::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
    )
}

/// The repository watcher's hook. Never calls or starts an adapter.
pub(crate) fn watcher_event(
    rt: &tokio::runtime::Handle,
    repo: &Path,
    paths: &[PathBuf],
    bus: &crate::app_event_bus::AppEventBus,
) {
    if lock(&BOUND).is_empty() {
        return;
    }
    let (repo, paths, bus) = (repo.to_path_buf(), paths.to_vec(), bus.clone());
    rt.spawn_blocking(move || {
        if let Ok(project) = tuic_ipc::paths::canonicalize_verbatim(&repo) {
            paths_changed(&project, &paths, &bus);
        }
    });
}

/// Called with every changed path of a canonical project. When a path is under
/// a watch path of the project's running adapter, publishes an invalidation.
/// Never starts an adapter: one that is not running has
/// no watch paths yet.
pub(crate) fn paths_changed(
    project: &Path,
    paths: &[PathBuf],
    bus: &crate::app_event_bus::AppEventBus,
) {
    {
        let bound = lock(&BOUND);
        let Some(entry) = bound.get(project) else {
            return;
        };
        let Some(watch) = entry.backend.running_watch_paths() else {
            return;
        };
        // Windows canonicalizes the project to a verbatim `\\?\C:\…` path, while
        // the adapter and the watcher report `C:\…`; `starts_with` compares the
        // prefixes literally, so both sides are compared in portable spelling.
        let spelled = |path: &Path| {
            PathBuf::from(tuic_core::path_spelling::portable_spelling(
                &path.to_string_lossy(),
            ))
        };
        let watch: Vec<PathBuf> = watch.iter().map(|root| spelled(root)).collect();
        if !paths
            .iter()
            .any(|path| watch.iter().any(|root| spelled(path).starts_with(root)))
        {
            return;
        }
    }
    publish(bus, project);
}

fn publish(bus: &crate::app_event_bus::AppEventBus, project: &Path) {
    #[cfg(feature = "desktop")]
    if let Some(state) = STATE.get().and_then(std::sync::Weak::upgrade)
        && let Some(app) = state.app_handle.read().as_ref()
    {
        use tauri::Emitter;
        let _ = app.emit(
            "stories-changed",
            serde_json::json!({
                "repo_path": project.to_string_lossy(),
            }),
        );
    }
    let _ = bus.send(crate::state::AppEvent::StoriesChanged {
        repo_path: project.to_string_lossy().into_owned(),
    });
}

/// The running daemon, held weakly for desktop invalidations without extending its lifetime.
static STATE: OnceLock<std::sync::Weak<crate::AppState>> = OnceLock::new();

pub(crate) fn initialize_events(state: &Arc<crate::AppState>) {
    let _ = STATE.set(Arc::downgrade(state));
}

#[cfg(test)]
mod selection_regressions {
    use super::*;

    /// Catches: an ordinary unmarked project showing internal marker/retention
    /// terminology instead of the product storage explanation.
    #[test]
    fn unmarked_native_project_has_product_storage_reason() {
        let config = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let project_dir = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
        let project = tuic_ipc::paths::canonical_path(project_dir.path()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let plan = crate::stories::StoryStore::open()
            .unwrap()
            .create_plan(crate::stories::NewPlan {
                project: project.to_string_lossy().into_owned(),
                title: "Open native".into(),
                source: "plan.md".into(),
            })
            .unwrap();
        let plain = status(&project);
        assert_eq!(plain.backend, "native");
        assert!(!plain.reason.contains("Wiz"), "{}", plain.reason);
        assert_eq!(
            plain.reason,
            "Plans and stories are stored in TUICommander."
        );
        assert_eq!(
            crate::stories::StoryStore::open()
                .unwrap()
                .get_plan(&plan.id)
                .unwrap(),
            plan
        );
    }
}
