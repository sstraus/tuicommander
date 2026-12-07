//! HTTP/IPC adapters for the application launch service.
use super::guards::CallerAuthority;
use crate::launch_service::transaction::{self, Request, Workspace};
use crate::{AppState, launch_service::Authority};
use axum::{
    Json,
    extract::{ConnectInfo, State},
};
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc};

pub(crate) async fn execute(state: &Arc<AppState>, caller: CallerAuthority, args: &Value) -> Value {
    execute_authority(state, Authority::from(caller), args).await
}

pub(crate) async fn http(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: Option<axum::Extension<super::guards::UserAuthenticated>>,
    Json(request): Json<Value>,
) -> Json<Value> {
    let caller = CallerAuthority::from_request(addr, user.map(|axum::Extension(marker)| marker));
    Json(execute(&state, caller, &request).await)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn managed_agent_launch(
    state: tauri::State<'_, Arc<AppState>>,
    request: Value,
) -> Result<Value, String> {
    let state = Arc::clone(state.inner());
    Ok(execute_authority(&state, Authority::Internal, &request).await)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRequest {
    idempotency_key: String,
    parent_session_id: String,
    name: String,
    keep_open: bool,
    workspace: Workspace,
    spawn: Value,
}

pub(crate) fn parse(body: Value) -> Result<Request, String> {
    let request: WireRequest =
        serde_json::from_value(body).map_err(|error| format!("Invalid launch request: {error}"))?;
    if !request.spawn.is_object() {
        return Err("spawn must be an object of agent spawn arguments".into());
    }
    for reserved in [
        "action",
        "name",
        "keep_open",
        "cwd",
        "parent_session_id",
        "idempotency_key",
        "acp",
    ] {
        if request.spawn.get(reserved).is_some() {
            return Err(format!(
                "spawn.{reserved} is owned by the launch transaction"
            ));
        }
    }
    if request.spawn["prompt"].as_str().is_none() {
        return Err("spawn.prompt is required".into());
    }
    let mut args = request.spawn.clone();
    args["action"] = serde_json::json!("spawn");
    let spawn_request = super::spawn_adapter::parse(&args).map_err(|error| {
        error["error"]
            .as_str()
            .unwrap_or("Invalid spawn request")
            .to_owned()
    })?;
    Ok(Request {
        idempotency_key: request.idempotency_key,
        parent_session_id: request.parent_session_id,
        name: request.name,
        keep_open: request.keep_open,
        workspace: request.workspace,
        spawn: request.spawn,
        spawn_request,
    })
}

async fn execute_authority(state: &Arc<AppState>, caller: Authority, args: &Value) -> Value {
    async {
        if !caller.is_owner() {
            return Err(
                "Managed launch is restricted to localhost or authenticated connections".to_owned(),
            );
        }
        if let Some(id) = args.get("launch_id") {
            let id = id.as_str().ok_or("launch_id must be a string")?;
            if args
                .as_object()
                .is_some_and(|map| map.keys().any(|key| key != "action" && key != "launch_id"))
            {
                return Err("launch_id reads cannot include launch mutations".into());
            }
            return transaction::read(state, id)
                .await?
                .map(present_receipt)
                .ok_or_else(|| "Unknown launch_id".into());
        }
        let mut body = args.clone();
        if let Some(map) = body.as_object_mut() {
            map.remove("action");
        }
        let request = parse(body)?;
        transaction::launch(state, caller, request, true)
            .await
            .map(present_receipt)
    }
    .await
    .unwrap_or_else(|error: String| serde_json::json!({"error":error}))
}

fn present_receipt(receipt: transaction::Receipt) -> Value {
    let mut result = serde_json::json!(receipt);
    // Historical records already contain wire receipts. New records retain
    // typed delivery state and get the same presentation at the adapter edge.
    if result["child"].get("prompt_deferred").is_some()
        && let Ok(child) = serde_json::from_value(result["child"].clone())
    {
        result["child"] = super::spawn_adapter::response(Ok(child));
    }
    result
}
