//! The loopback HTTP listener ego's `tuicommander` MCP entry points at.
//!
//! One route, `/mcp`, on `127.0.0.1` and an OS-assigned port, and nothing else:
//! it is not the application router, so none of the application's routes are
//! reachable through it. Every request must carry the bearer token minted for
//! its ACP connection; a request without a live one is refused with 401 before
//! anything is parsed. The token maps to a peer and an origin the host issued,
//! so what ego may do here is what that peer may do, never what a header says.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::acp::{McpBridge, McpBridgeError, McpGrant};

const INVALID_REQUEST: i32 = -32600;
const PARSE_ERROR: i32 = -32700;
const INVALID_PARAMS: i32 = -32602;

/// Bind the listener and tell `bridge` where it is. Returns the bound address.
///
/// # Errors
/// Returns the bind error; no credential is minted until this succeeds.
pub async fn serve_mcp_bridge(bridge: Arc<McpBridge>) -> std::io::Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let router = Router::new()
        .route("/mcp", post(post_mcp).get(get_mcp))
        .with_state(Arc::clone(&bridge));
    bridge.set_endpoint(format!("http://{address}/mcp"));
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            tracing::error!(source = "mcp_bridge", "ego MCP listener stopped: {error}");
        }
    });
    Ok(address)
}

/// The grant a request's bearer token stands for. The token is read here and
/// nowhere else, and never reaches a log line or an error body.
fn authorized(bridge: &McpBridge, headers: &HeaderMap) -> Result<Arc<McpGrant>, Box<Response>> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    token
        .and_then(|token| bridge.authorize(token))
        .ok_or_else(|| {
            Box::new(
                (
                    StatusCode::UNAUTHORIZED,
                    [(header::WWW_AUTHENTICATE, "Bearer")],
                    "a live bearer token is required",
                )
                    .into_response(),
            )
        })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Response {
    rpc_reply(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
}

fn rpc_reply(body: &Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn post_mcp(
    State(bridge): State<Arc<McpBridge>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let grant = match authorized(&bridge, &headers) {
        Ok(grant) => grant,
        Err(refusal) => return *refusal,
    };
    let Ok(frame) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(Value::Null, PARSE_ERROR, "the body is not JSON");
    };
    let Some(method) = frame.get("method").and_then(Value::as_str) else {
        // A response to a request the server never sends has nowhere to go.
        return rpc_error(
            frame.get("id").cloned().unwrap_or(Value::Null),
            INVALID_REQUEST,
            "a single JSON-RPC request or notification is expected",
        );
    };
    let params = match frame.get("params") {
        None | Some(Value::Null) => None,
        Some(Value::Object(params)) => Some(params.clone()),
        Some(_) => {
            return rpc_error(
                frame.get("id").cloned().unwrap_or(Value::Null),
                INVALID_PARAMS,
                "params must be an object",
            );
        }
    };
    let Some(id) = frame.get("id").cloned() else {
        grant.notification(method.to_owned(), params);
        return StatusCode::ACCEPTED.into_response();
    };
    // The call runs inside this handler's future: when ego drops the request,
    // hyper drops the future, and the tool stops at its next await.
    match grant.message(method.to_owned(), params).await {
        Ok(result) => rpc_reply(&json!({ "jsonrpc": "2.0", "id": id, "result": result })),
        Err(McpBridgeError {
            code,
            message,
            data,
        }) => {
            let mut error = json!({ "code": code, "message": message });
            if let Some(data) = data {
                error["data"] = data;
            }
            rpc_reply(&json!({ "jsonrpc": "2.0", "id": id, "error": error }))
        }
    }
}

/// What the server says to ego unprompted, as the stream the MCP HTTP transport
/// defines for it.
async fn get_mcp(State(bridge): State<Arc<McpBridge>>, headers: HeaderMap) -> Response {
    let grant = match authorized(&bridge, &headers) {
        Ok(grant) => grant,
        Err(refusal) => return *refusal,
    };
    let mut frames = grant.subscribe();
    let stream = async_stream::stream! {
        loop {
            match frames.recv().await {
                Ok(frame) => {
                    let mut body = json!({ "jsonrpc": "2.0", "method": frame.method });
                    if let Some(params) = frame.params {
                        body["params"] = Value::Object(params);
                    }
                    yield Ok::<_, std::convert::Infallible>(Event::default().data(body.to_string()));
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    };
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(std::time::Duration::from_secs(15)))
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::{Map, Value, json};

    use super::*;
    use crate::acp::{McpBridgeHost, McpNotify, McpReply};

    /// Answers `tools/list`, hangs on `tools/call`, and remembers both the
    /// peer it was opened for and whether a hanging call was dropped.
    #[derive(Default)]
    struct Host {
        peers: parking_lot::Mutex<Vec<Option<String>>>,
        calling: AtomicBool,
        abandoned: Arc<AtomicBool>,
        notify: parking_lot::Mutex<Option<McpNotify>>,
    }

    struct Abandoned(Arc<AtomicBool>);

    impl Drop for Abandoned {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    impl McpBridgeHost for Host {
        fn has_inbox_subscriber(&self, _: &str) -> bool {
            false
        }

        fn connect(&self, peer: Option<&str>, notify: McpNotify) -> Result<String, McpBridgeError> {
            self.peers.lock().push(peer.map(str::to_owned));
            *self.notify.lock() = Some(notify);
            Ok("link".to_owned())
        }

        fn message(&self, _: &str, method: String, _: Option<Map<String, Value>>) -> McpReply {
            let held = Abandoned(Arc::clone(&self.abandoned));
            let calling = method == "tools/call";
            if calling {
                self.calling.store(true, Ordering::SeqCst);
            }
            Box::pin(async move {
                if calling {
                    let _held = held;
                    return std::future::pending().await;
                }
                Ok(json!({ "tools": [] }))
            })
        }

        fn notification(&self, _: &str, _: String, _: Option<Map<String, Value>>) {}

        fn disconnect(&self, _: &str) {}
    }

    const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

    async fn serving() -> (Arc<McpBridge>, Arc<Host>, String) {
        let bridge = McpBridge::new();
        serve_mcp_bridge(Arc::clone(&bridge)).await.expect("bind");
        let host = Arc::new(Host::default());
        (bridge, host, String::new())
    }

    fn mint(bridge: &McpBridge, host: &Arc<Host>) -> crate::acp::McpCredential {
        bridge
            .mint(host.clone(), Some(PEER.to_owned()), None)
            .expect("an endpoint exists")
    }

    // Catches: a request without a live token reaching the host — the route
    // answering before it looks at the Authorization header.
    #[tokio::test]
    async fn a_request_without_the_token_gets_401_and_reaches_nothing() {
        let (bridge, host, _) = serving().await;
        let credential = mint(&bridge, &host);
        let client = reqwest::Client::new();
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});

        for authorization in [
            None,
            Some("Bearer tuic_never-minted"),
            Some("tuic-no-scheme"),
        ] {
            let mut request = client.post(&credential.url).json(&body);
            if let Some(value) = authorization {
                request = request.header("Authorization", value);
            }
            let response = request.send().await.expect("answered");
            assert_eq!(response.status(), 401, "{authorization:?}");
        }
        let stream = client.get(&credential.url).send().await.expect("answered");
        assert_eq!(stream.status(), 401, "the notification stream is gated too");
        assert!(host.peers.lock().is_empty(), "nothing opened a host link");

        let ok = client
            .post(&credential.url)
            .header("Authorization", format!("Bearer {}", credential.token))
            .json(&body)
            .send()
            .await
            .expect("answered");
        assert_eq!(ok.status(), 200);
        let reply: Value = ok.json().await.expect("json");
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"], json!({ "tools": [] }));
        assert_eq!(*host.peers.lock(), vec![Some(PEER.to_owned())]);
    }

    // Catches: a revoked token still honoured because the grant outlives the
    // connection, and a link opened by a request that raced the revocation.
    #[tokio::test]
    async fn a_revoked_token_gets_401_and_a_held_grant_is_refused() {
        let (bridge, host, _) = serving().await;
        let credential = mint(&bridge, &host);
        let held = bridge.authorize(&credential.token).expect("live");

        bridge.revoke(&credential.token);

        let response = reqwest::Client::new()
            .post(&credential.url)
            .header("Authorization", format!("Bearer {}", credential.token))
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .expect("answered");
        assert_eq!(response.status(), 401);
        let late = held.message("tools/list".to_owned(), None).await;
        assert_eq!(late.expect_err("revoked").code, -32600);
        assert!(host.peers.lock().is_empty(), "a late request opens nothing");
    }

    // Catches: a tool call that keeps running after ego dropped its request,
    // which would go on driving terminals ego gave up on.
    #[tokio::test]
    async fn dropping_the_request_stops_a_pending_tool_call() {
        let (bridge, host, _) = serving().await;
        let credential = mint(&bridge, &host);
        let call = tokio::spawn({
            let (url, token) = (credential.url.clone(), credential.token.clone());
            async move {
                reqwest::Client::new()
                    .post(url)
                    .header("Authorization", format!("Bearer {token}"))
                    .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}))
                    .send()
                    .await
            }
        });
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while !host.calling.load(Ordering::SeqCst) {
            assert!(tokio::time::Instant::now() < deadline, "the call started");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        call.abort();
        while !host.abandoned.load(Ordering::SeqCst) {
            assert!(tokio::time::Instant::now() < deadline, "the call stopped");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    // Catches: the Debug of a credential printing the token, one `{:?}` from a log.
    #[test]
    fn a_credential_never_prints_its_token() {
        let credential = crate::acp::McpCredential {
            url: "http://127.0.0.1:1/mcp".to_owned(),
            token: "tuic_secret-value".to_owned(),
        };
        assert!(!format!("{credential:?}").contains("secret-value"));
    }
}
