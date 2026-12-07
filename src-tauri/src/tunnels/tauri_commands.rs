use std::sync::Arc;

use super::profile::TunnelProfile;
use super::storage::ProfileStore;
use crate::AppState;

#[tauri::command]
pub(crate) fn list_tunnel_profiles(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<TunnelProfile>, String> {
    ProfileStore::load_all(&state.data_dir, None).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn save_tunnel_profile(
    state: tauri::State<'_, Arc<AppState>>,
    mut profile: serde_json::Value,
) -> Result<String, String> {
    if profile
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .is_empty()
    {
        profile["id"] = serde_json::Value::String(uuid::Uuid::new_v4().to_string());
    }
    let profile: TunnelProfile = serde_json::from_value(profile).map_err(|e| e.to_string())?;
    super::commands::save_profile(&state, profile)
}

#[tauri::command]
pub(crate) fn delete_tunnel_profile(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
) -> Result<bool, String> {
    super::commands::delete_profile(&state, &id)
}

#[tauri::command]
pub(crate) async fn start_tunnel(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
) -> Result<String, String> {
    let profiles = ProfileStore::load_all(&state.data_dir, None).map_err(|e| e.to_string())?;
    let profile = profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "profile not found".to_string())?;
    state.tunnel_manager.start(profile).await
}

#[tauri::command]
pub(crate) fn stop_tunnel(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
) -> Result<(), String> {
    state.tunnel_manager.stop(&id)
}

#[tauri::command]
pub(crate) fn list_active_tunnels(
    state: tauri::State<'_, Arc<AppState>>,
) -> Vec<serde_json::Value> {
    state
        .tunnel_manager
        .list()
        .into_iter()
        .map(|(id, status)| {
            serde_json::json!({
                "id": id,
                "status": super::commands::status_to_frontend(&status),
                "started_at": chrono::Utc::now().to_rfc3339(),
            })
        })
        .collect()
}

#[tauri::command]
pub(crate) fn get_tunnel_status(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
) -> Result<serde_json::Value, String> {
    state
        .tunnel_manager
        .get_status(&id)
        .map(|status| {
            serde_json::json!({
                "id": id,
                "status": super::commands::status_to_frontend(&status),
                "started_at": chrono::Utc::now().to_rfc3339(),
            })
        })
        .ok_or_else(|| "tunnel not found".to_string())
}

#[tauri::command]
pub(crate) fn list_ssh_config_hosts() -> Vec<String> {
    super::commands::load_ssh_config_hosts().unwrap_or_default()
}

#[tauri::command]
pub(crate) fn list_discovered_ssh_hosts() -> Result<super::discovery::DiscoveredHosts, String> {
    super::commands::load_discovered_hosts()
}

#[tauri::command]
pub(crate) async fn probe_discovered_ssh_host(
    target: String,
    port: Option<u16>,
) -> Result<super::commands::SshHostStatus, String> {
    super::commands::probe_discovered_host(&target, port).await
}

#[tauri::command]
pub(crate) async fn probe_ssh_config_hosts() -> Result<Vec<super::commands::SshHostStatus>, String>
{
    super::commands::probe_ssh_config_hosts().await
}

#[tauri::command]
pub(crate) fn get_tunnel_audit(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
    limit: Option<usize>,
) -> Result<Vec<serde_json::Value>, String> {
    let limit = limit.unwrap_or(20);
    let events = state
        .tunnel_audit
        .lock()
        .query_by_tunnel(&id, limit)
        .map_err(|e| e.to_string())?;

    Ok(events.iter().map(super::commands::audit_row).collect())
}

#[tauri::command]
pub(crate) async fn list_ssh_agent_keys() -> Result<super::commands::SshAgentInfo, String> {
    super::commands::ssh_agent_info().await
}
