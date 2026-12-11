use std::sync::{Arc, Mutex};

use super::transport::{PLUGIN_EGRESS, REDIRECTS, ReqwestTransport, TIMEOUT_MS};
use axum::response::IntoResponse;
use axum::{Router, body::to_bytes, extract::Request, http::StatusCode, routing::any};
use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method};
use tuic_gateway::model::{L1_ONLY, TransportError, WireRequest};
use tuic_gateway::ports::Transport;

async fn echo(request: Request) -> (StatusCode, [(&'static str, String); 2], Vec<u8>) {
    let (method, accept, version) = {
        let header = |name: &str| {
            request
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("<missing>")
                .to_owned()
        };
        (
            request.method().to_string(),
            header("accept"),
            header("x-github-api-version"),
        )
    };
    let body = to_bytes(request.into_body(), 1024).await.unwrap();
    let echoed = format!(
        "{method}|{accept}|{version}|{}",
        String::from_utf8_lossy(&body)
    );
    (
        StatusCode::CREATED,
        [
            ("etag", "\"abc\"".to_owned()),
            ("x-ratelimit-remaining", "41".to_owned()),
        ],
        echoed.into_bytes(),
    )
}

async fn serve() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(any(echo)))
            .await
            .unwrap();
    });
    format!("http://{addr}/repos/o/r")
}

#[tokio::test]
async fn adapter_sends_headers_body_and_returns_status_headers_bytes() {
    let url = serve().await;
    let mut headers = HeaderMap::new();
    headers.insert(
        "accept",
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers.insert(
        "x-github-api-version",
        HeaderValue::from_static("2022-11-28"),
    );
    let transport = ReqwestTransport::new(reqwest::Client::new());

    let response = transport
        .send(WireRequest {
            method: Method::POST,
            url: url.parse().unwrap(),
            headers,
            body: Some(Bytes::from_static(b"{\"k\":1}")),
        })
        .await
        .unwrap();

    assert_eq!(response.status, 201);
    assert_eq!(response.headers["etag"], "\"abc\"");
    assert_eq!(response.headers["x-ratelimit-remaining"], "41");
    assert_eq!(
        response.body,
        Bytes::from("POST|application/vnd.github+json|2022-11-28|{\"k\":1}")
    );
}

/// A server that answers `/hop` with a redirect to `/end` and records, for every
/// request it receives, the `x-tuic-*` header names it carried.
async fn serve_recording() -> (String, Arc<Mutex<Vec<Vec<String>>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let handler = move |request: Request| {
        let record = record.clone();
        async move {
            let markers = request
                .headers()
                .keys()
                .map(HeaderName::as_str)
                .filter(|name| name.starts_with("x-tuic-"))
                .map(str::to_owned)
                .collect();
            record.lock().unwrap().push(markers);
            if request.uri().path() == "/hop" {
                (StatusCode::FOUND, [("location", "/end")]).into_response()
            } else {
                StatusCode::OK.into_response()
            }
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(any(handler)))
            .await
            .unwrap();
    });
    (format!("http://{addr}/hop"), seen)
}

// Catches: a marker header (plugin egress, redirect policy, timeout, L1-only)
// that one client path or a followed redirect hop sends to the provider host.
#[tokio::test]
async fn no_marker_header_reaches_the_wire() {
    let (url, seen) = serve_recording().await;
    let transport = ReqwestTransport::new(reqwest::Client::new());
    let marked = |markers: &[(HeaderName, &'static str)]| {
        let mut headers = HeaderMap::new();
        for (name, value) in markers {
            headers.insert(name.clone(), HeaderValue::from_static(value));
        }
        WireRequest {
            method: Method::GET,
            url: url.parse().unwrap(),
            headers,
            body: None,
        }
    };
    // Each case with the requests it makes: a followed redirect makes two.
    let cases = [
        (vec![(TIMEOUT_MS, "5000"), (L1_ONLY, "1")], 2),
        (vec![(REDIRECTS, "limited"), (TIMEOUT_MS, "5000")], 2),
        (vec![(REDIRECTS, "none"), (TIMEOUT_MS, "5000")], 1),
        (
            vec![
                (PLUGIN_EGRESS, "1"),
                (L1_ONLY, "1"),
                (REDIRECTS, "limited"),
                (TIMEOUT_MS, "5000"),
            ],
            1,
        ),
    ];
    let mut expected = 0;
    for (markers, requests) in &cases {
        transport.send(marked(markers)).await.unwrap();
        transport.send_stream(marked(markers)).await.unwrap();
        expected += 2 * requests;
    }

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), expected, "{seen:?}");
    assert!(seen.iter().all(Vec::is_empty), "{seen:?}");
}

#[tokio::test]
async fn adapter_reports_a_refused_connection_as_connect() {
    // An established connection holds the port after the listener closes.
    // New connections are refused; on macOS a bound but never listening
    // socket can leave the connection pending instead.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _peer = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (_reserved, _) = listener.accept().await.unwrap();
    drop(listener);
    let transport = ReqwestTransport::new(reqwest::Client::builder().no_proxy().build().unwrap());
    let err = transport
        .send(WireRequest {
            method: Method::GET,
            url: format!("http://{addr}/").parse().unwrap(),
            headers: HeaderMap::new(),
            body: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, TransportError::Connect(_)), "{err:?}");
}
