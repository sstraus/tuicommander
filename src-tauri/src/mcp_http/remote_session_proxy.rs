//! Same-origin transport for sessions advertised by a connected daemon.
//! Only the desktop router installs this layer; the daemon always serves its
//! own local PTYs. The phone credential is replaced with the owner's token.

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::extract::{Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::AppState;

const PROXY_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn owner_url(
    state: &AppState,
    session_id: &str,
    path: &str,
    query: Option<&str>,
) -> Option<Result<reqwest::Url, StatusCode>> {
    let connection = crate::remote_mirror::owner_connection(state, session_id)?;
    let Some(base_url) = state.remote.base_url(&connection) else {
        return Some(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let mut url = match reqwest::Url::parse(&base_url) {
        Ok(url) => url,
        Err(_) => return Some(Err(StatusCode::SERVICE_UNAVAILABLE)),
    };
    url.set_path(path);
    url.set_query(query);
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(name, _)| name != "token")
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    {
        let mut query = url.query_pairs_mut();
        for (name, value) in pairs {
            query.append_pair(&name, &value);
        }
        if let Some(token) = state.remote.token(&connection) {
            query.append_pair("token", &token);
        }
    }
    Some(Ok(url))
}

pub(super) async fn proxy_http(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_owned();
    let attachment = path == "/attachments/upload";
    let session_id = if attachment {
        Query::<crate::attachments::UploadQuery>::try_from_uri(request.uri())
            .ok()
            .filter(|query| query.kind == "pty")
            .map(|query| query.id.clone())
    } else {
        path.strip_prefix("/sessions/")
            .and_then(|rest| rest.split('/').next())
            .map(str::to_owned)
    };
    let Some(session_id) = session_id else {
        return next.run(request).await;
    };
    if session_id.is_empty()
        || state.session_maps.sessions.contains_key(&session_id)
        || request.headers().contains_key(header::UPGRADE)
    {
        return next.run(request).await;
    }
    let Some(owner) = owner_url(&state, &session_id, &path, request.uri().query()) else {
        return next.run(request).await;
    };
    let url = match owner {
        Ok(url) => url,
        Err(status) => return status.into_response(),
    };
    let method = match reqwest::Method::from_bytes(request.method().as_str().as_bytes()) {
        Ok(method) => method,
        Err(_) => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    let content_type = request.headers().get(header::CONTENT_TYPE).cloned();
    // Binary attachments use their configured per-file cap, not the JSON RPC cap.
    let body_limit = if attachment {
        usize::try_from(state.config.read().attachment_max_bytes).unwrap_or(usize::MAX)
    } else {
        super::MAX_BODY_BYTES
    };
    let bytes = match to_bytes(request.into_body(), body_limit).await {
        Ok(bytes) => bytes,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    // A multi-megabyte attachment over a slow owner link outlasts the RPC
    // timeout; the server request layer still bounds it.
    let timeout = if attachment {
        super::REQUEST_TIMEOUT
    } else {
        PROXY_TIMEOUT
    };
    let mut upstream = state
        .remote
        .http_client()
        .request(method, url)
        .timeout(timeout);
    if let Some(content_type) = content_type {
        upstream = upstream.header(header::CONTENT_TYPE, content_type);
    }
    let response = match upstream.body(bytes).send().await {
        Ok(response) => response,
        Err(error) => {
            // The URL carries the owner token as `?token=`.
            tracing::warn!(
                session_id,
                "remote session request failed: {}",
                error.without_url()
            );
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let status = response.status();
    let content_type = response.headers().get(header::CONTENT_TYPE).cloned();
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(
                session_id,
                "remote session response failed: {}",
                error.without_url()
            );
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let mut response = Response::builder().status(status);
    if let Some(content_type) = content_type {
        response = response.header(header::CONTENT_TYPE, content_type);
    }
    response
        .body(Body::from(bytes))
        .expect("valid proxied response")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;

    // Catches: mirrored uploads return a local 404, inherit the 2 MiB JSON cap,
    // or reach the owner with the phone's credential instead of its own.
    #[tokio::test]
    async fn mirrored_attachment_uploads_store_bytes_on_the_authenticated_owner() {
        let owner = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::state::tests_support::insert_dummy_session(&owner, "remote-upload");
        *owner.session_token.write() = "attachment-owner-token".into();
        owner.config.write().services.auth.require_local_auth = true;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = crate::mcp_http::build_remote_router(owner.clone());
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let local = Arc::new(crate::state::tests_support::make_test_app_state());
        crate::remote_mirror::store_seed_for_test(
            &local,
            "upload-owner",
            vec![crate::mcp_http::types::SessionInfo {
                session_id: "remote-upload".into(),
                ..Default::default()
            }],
        );
        local.remote.force_connected_for_test(
            "upload-owner",
            &format!("http://{addr}"),
            Some("attachment-owner-token"),
        );
        let app = crate::mcp_http::build_router(local.clone(), false, true);
        for (name, bytes) in [
            ("tiny.png", b"\x89PNG\r\n\x1a\n".to_vec()),
            ("photo.jpg", vec![0xab; 3 * 1024 * 1024]),
        ] {
            let response = app.clone().oneshot(
                HttpRequest::post(format!("/attachments/upload?kind=pty&id=remote-upload&name={name}&token=phone-token"))
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header(header::COOKIE, "tui-session=phone-token")
                    .body(Body::from(bytes.clone()))
                    .unwrap(),
            ).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            let reply: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            let path = std::path::Path::new(reply["path"].as_str().unwrap());
            let directory = tuic_ipc::paths::canonicalize_verbatim(&owner.data_dir)
                .unwrap()
                .join("attachments")
                .join("pty-remote-upload");
            assert_eq!(path.parent(), Some(directory.as_path()));
            assert_eq!(reply["size"].as_u64().unwrap(), bytes.len() as u64);
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        assert!(!local.data_dir.join("attachments").exists());
        // A connected owner must still enforce the configured attachment cap.
        local.config.write().attachment_max_bytes = 4;
        let limited = app
            .clone()
            .oneshot(
                HttpRequest::post("/attachments/upload?kind=pty&id=remote-upload&name=large.png")
                    .body(Body::from("12345"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(limited.status(), StatusCode::PAYLOAD_TOO_LARGE);
        // An unavailable mirrored owner must not fall through to local storage.
        crate::remote_mirror::store_seed_for_test(
            &local,
            "offline-owner",
            vec![crate::mcp_http::types::SessionInfo {
                session_id: "offline-upload".into(),
                ..Default::default()
            }],
        );
        let offline = app
            .oneshot(
                HttpRequest::post("/attachments/upload?kind=pty&id=offline-upload&name=tiny.png")
                    .body(Body::from("png"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(offline.status(), StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }
}
