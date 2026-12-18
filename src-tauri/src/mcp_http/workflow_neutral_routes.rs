use super::*;

pub(super) async fn post_action(
    State(state): State<Arc<AppState>>,
    caller: Option<CallerAuthority>,
    Query(q): Query<types::PathQuery>,
    Json(action): Json<crate::workflows::neutral_api::model::NeutralAction>,
) -> Response {
    let authority = caller.unwrap_or(CallerAuthority::LOCAL);
    if let Err(response) = authority.require_owner() {
        return response.into_response();
    }
    let result = tokio::task::spawn_blocking(move || {
        crate::workflows::neutral_api::neutral_action(
            &state,
            &q.path,
            action,
            authority
                .is_owner()
                .then_some(crate::workflows::NativeCaller::Owner),
        )
    })
    .await
    .map_err(|e| format!("neutral workflow task failed: {e}"))
    .and_then(|r| r);
    neutral_result(result)
}

/// A caller refusal answers its 4xx; every other failure stays a 500 fault.
/// Keep MCP's display error and include its RPC code separately.
fn neutral_result(
    result: Result<crate::workflows::neutral_api::model::NeutralReply, String>,
) -> Response {
    use crate::workflows::neutral_api::refusal::{Refusal, classify};
    match result {
        Err(error) => match classify(&error) {
            Some(kind) => (
                match kind {
                    Refusal::NotFound => StatusCode::NOT_FOUND,
                    Refusal::Conflict => StatusCode::CONFLICT,
                    Refusal::Invalid => StatusCode::BAD_REQUEST,
                    Refusal::Forbidden => StatusCode::FORBIDDEN,
                },
                Json(crate::error_code::RpcError::from_refusal(error)),
            )
                .into_response(),
            None => err_500(&error),
        },
        result => json_result(result),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::Request,
    };
    use std::net::SocketAddr;
    use tower::ServiceExt;

    // Catches: a remote caller without verified credentials reaches trigger
    // replay, while a genuinely authenticated remote owner is rejected.
    #[tokio::test]
    async fn neutral_transport_replay_requires_verified_owner_for_remote_callers() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = project.path().canonical_path().unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        for verified in [false, true] {
            let mut request=Request::builder().method("POST").uri(format!("/workflows/neutral/action?path={}",path.display())).header("content-type","application/json").body(Body::from(serde_json::json!({"action":"replay_trigger","binding_id":"binding","resource":"resource","generation":"generation","replay_id":"replay"}).to_string())).unwrap();
            request
                .extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 1], 1234))));
            if verified {
                request
                    .extensions_mut()
                    .insert(CallerAuthority::verified(SocketAddr::from((
                        [192, 0, 2, 1],
                        1234,
                    ))));
            }
            let response = build_router(state.clone(), false, true)
                .oneshot(request)
                .await
                .unwrap();
            if !verified {
                assert_eq!(response.status(), StatusCode::FORBIDDEN);
                let value: serde_json::Value = serde_json::from_slice(
                    &to_bytes(response.into_body(), usize::MAX).await.unwrap(),
                )
                .unwrap();
                assert_eq!(
                    value["error"],
                    "This endpoint requires loopback access or authentication"
                );
            } else {
                assert_ne!(response.status(), StatusCode::FORBIDDEN);
                let value: serde_json::Value = serde_json::from_slice(
                    &to_bytes(response.into_body(), usize::MAX).await.unwrap(),
                )
                .unwrap();
                assert_eq!(value["error"], "native catalog not installed");
            }
        }
    }
    async fn post_neutral(
        state: &Arc<AppState>,
        path: &std::path::Path,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/workflows/neutral/action?path={}", path.display()))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1234))));
        let response = build_router(state.clone(), false, true)
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        (status, value)
    }

    // Catches: a caller refusal (unknown id, stale revision, bad input) answers
    // 500, so a client cannot tell it from a server fault and may retry it.
    #[tokio::test]
    async fn neutral_transport_refusals_answer_4xx_with_unchanged_text() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = project.path().canonical_path().unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let definition = serde_json::json!({"control":{"nodes":{"start":{"type":"start"},"end":{"type":"end","outcome":"done"}},"edges":{"start":{"next":"end"}}},"inputs":{"fields":{}},"outputs":{"fields":{}},"outcomes":["done"],"subject":null,"instances":[],"input_bindings":{},"conditions":{},"collections":{},"loops":{},"forks":{},"output_bindings":{},"subflows":[]});
        let (status, draft) = post_neutral(
            &state,
            &path,
            serde_json::json!({"action":"create_draft","name":"d","definition":definition}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{draft}");
        let id = draft["value"]["id"].as_str().unwrap().to_owned();
        let cases = [
            (
                "unknown draft",
                serde_json::json!({"action":"get_draft","id":"missing"}),
                StatusCode::NOT_FOUND,
                "not_found: neutral draft not found in project",
            ),
            (
                "unknown run",
                serde_json::json!({"action":"inspect","run_id":"missing","after_sequence":0,"limit":10}),
                StatusCode::NOT_FOUND,
                "not_found: neutral run not found",
            ),
            (
                "stale draft revision",
                serde_json::json!({"action":"update_draft","id":id,"expected_revision":99,"name":"n","definition":definition}),
                StatusCode::CONFLICT,
                "conflict: neutral draft revision changed or project does not own draft",
            ),
            (
                "bad cursor",
                serde_json::json!({"action":"inspect","run_id":"missing","after_sequence":0,"limit":0}),
                StatusCode::BAD_REQUEST,
                "invalid: invalid neutral event cursor or limit",
            ),
            (
                "empty draft name",
                serde_json::json!({"action":"create_draft","name":" ","definition":definition}),
                StatusCode::BAD_REQUEST,
                "invalid: neutral draft requires a bounded nonempty name",
            ),
        ];
        for (name, body, expected, text) in cases {
            let (status, value) = post_neutral(&state, &path, body).await;
            assert_eq!(status, expected, "{name}: {value}");
            assert_eq!(value["error"], text, "{name}");
            let code = match expected {
                StatusCode::NOT_FOUND => "not_found",
                StatusCode::CONFLICT => "conflict",
                StatusCode::BAD_REQUEST => "invalid",
                _ => unreachable!(),
            };
            assert_eq!(value["code"], code, "{name}");
        }
    }

    // Catches: the browser run list action is unmapped or requires an execution host just to read history.
    #[tokio::test]
    async fn neutral_transport_lists_project_runs_without_an_installed_host() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let path = project.path().canonical_path().unwrap();
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let (status, value) =
            post_neutral(&state, &path, serde_json::json!({"action":"list_runs"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value, serde_json::json!({"type":"runs","value":[]}));
    }
}
