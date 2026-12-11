//! Node control only: mounted on the private IPC router, never TCP or MCP tools.
use crate::state::AppState;
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use std::sync::Arc;

pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/workflows/credentials/register", post(register))
}

async fn register(
    State(state): State<Arc<AppState>>,
    Json(registration): Json<crate::workflows::FactoryCredentialRegistration>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .workflow_runtime
        .factory_credentials
        .register(registration)
        .map_err(|error| (StatusCode::CONFLICT, error))?;
    Ok(StatusCode::NO_CONTENT)
}
