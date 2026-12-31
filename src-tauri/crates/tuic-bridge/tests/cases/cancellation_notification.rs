#![cfg(unix)]

use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

// Catches any notification leaking an RPC response to stdout when an older
// HTTP server answers it, or cancellation disrupting the pending tool call.
#[tokio::test]
async fn cancellation_notification_is_silent_and_original_response_is_delivered_once() {
    let sockets = tuic_test_support::socket_dir();
    let socket = sockets.path().join("mcp.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let mut bridge = tuic_ipc::process::background_tokio_command(env!("CARGO_BIN_EXE_tuic-bridge"))
        .env("TUIC_SOCKET", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = bridge.stdin.take().unwrap();
    let original_reply = json!({"jsonrpc":"2.0","id":43,"result":{"content":[{"type":"text","text":"fixture completed"}]}});
    let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":43,"reason":"owned cancellation witness"}});
    let (observed, mut pending) = tokio::sync::mpsc::channel(2);
    let fixture_reply = original_reply.clone();
    let fixture_cancel = cancel.clone();
    let fixture = tokio::spawn(async move {
        let mut original = None;
        let mut calls = 0;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (mut stream, method, body) = read_request(stream).await;
            if method == "GET" {
                continue;
            } // SSE; no server notifications in this fixture.
            if method == "DELETE" {
                stream
                    .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
                    .await
                    .unwrap();
                return calls;
            }
            let reply = match body["method"].as_str().unwrap() {
                "initialize" => {
                    json!({"jsonrpc":"2.0","id":body["id"],"result":{"capabilities":{"tools":{}}}})
                }
                "tools/call" => {
                    calls += 1;
                    assert!(original.replace(stream).is_none());
                    observed.send("tools/call").await.unwrap();
                    continue;
                }
                "notifications/roots/list_changed" | "notifications/unknown" | "ping"
                    if body.get("id").is_none() =>
                {
                    assert!(body.get("id").is_none());
                    observed.send("notification").await.unwrap();
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32601,"message":"Method not found"}})
                }
                "notifications/cancelled" => {
                    assert_eq!(body, fixture_cancel);
                    write_reply(
                        &mut original.take().expect("tool call must be pending"),
                        &fixture_reply,
                    )
                    .await;
                    observed.send("cancel").await.unwrap();
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32601,"message":"Method not found"}})
                }
                "ping" => json!({"jsonrpc":"2.0","id":body["id"],"result":{}}),
                method => panic!("unexpected method {method}"),
            };
            write_reply(&mut stream, &reply).await;
        }
    });
    let finished = tokio::time::timeout(Duration::from_secs(20), async {
        stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":43,\"method\":\"tools/call\",\"params\":{\"name\":\"fixture__probe\",\"arguments\":{}}}\n").await.unwrap();
        assert_eq!(pending.recv().await, Some("tools/call"));
        for method in ["notifications/roots/list_changed", "notifications/unknown", "ping"] {
            let notification = json!({"jsonrpc":"2.0","method":method});
            stdin.write_all(format!("{notification}\n").as_bytes()).await.unwrap();
            assert_eq!(pending.recv().await, Some("notification"));
        }
        stdin.write_all(format!("{cancel}\n").as_bytes()).await.unwrap();
        assert_eq!(pending.recv().await, Some("cancel"));
        drop(stdin);
        bridge.wait_with_output().await.unwrap()
    }).await;
    if finished.is_err() {
        fixture.abort();
    }
    let output = finished.expect("bridge and fixture did not finish");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), fixture)
            .await
            .unwrap()
            .unwrap(),
        1
    );
    let responses: Vec<Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("unexpected stdout line"))
        .collect();
    assert_eq!(responses, [original_reply]);
}

async fn read_request(stream: UnixStream) -> (UnixStream, String, Value) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let method = line.split_whitespace().next().unwrap().to_string();
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (reader.into_inner(), method, body)
}

async fn write_reply(stream: &mut UnixStream, reply: &Value) {
    let body = reply.to_string();
    stream
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\nMcp-Session-Id: test-sid\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}
