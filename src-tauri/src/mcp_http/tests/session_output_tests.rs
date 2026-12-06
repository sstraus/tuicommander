use super::{build_router, call_mcp_tool, get_localhost, test_state};
use crate::state::{AppState, VT_LOG_BUFFER_CAPACITY, VtLogBuffer};
use axum::http::StatusCode;
use serde_json::{Value, json};
use tower::ServiceExt;

const HISTORY_ROWS: usize = 10_000;
const FRAGMENT_OFFSET: usize = HISTORY_ROWS - 1;
const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
const FRAGMENT_ROW: &str = "before stuvwxyzAB after";

fn install_cold_history(state: &AppState, session_id: &str) {
    let mut vt = VtLogBuffer::new(4, 32, VT_LOG_BUFFER_CAPACITY);
    // Let the two physical rows scroll out in separate reads so VT retains
    // their wrap boundary instead of merging them during capture.
    vt.process(format!("echo {SECRET}\r\nhistory\r\nhistory\r\n").as_bytes());
    let mut input = "history\r\n".repeat(HISTORY_ROWS - 5);
    input.push_str(FRAGMENT_ROW);
    input.push_str("\r\nscreen\r\nscreen\r\nscreen\r\n");
    for chunk in input.as_bytes().chunks(4096) {
        vt.process(chunk);
    }

    assert_eq!(vt.oldest_offset(), 0);
    assert_eq!(vt.lines().len(), HISTORY_ROWS);
    assert!(vt.lines()[0].wrapped);
    assert_eq!(
        format!("{}{}", vt.lines()[0].text(), vt.lines()[1].text()),
        format!("echo {SECRET}")
    );
    assert_eq!(vt.lines()[FRAGMENT_OFFSET].text(), FRAGMENT_ROW);
    vt.observe_owned_log_snapshots();
    state
        .grid
        .vt_log_buffers
        .insert(session_id.to_owned(), parking_lot::Mutex::new(vt));
}

fn assert_session_output(state: &AppState, session_id: &str, output: Value) {
    assert_eq!(output["data"], "before [REDACTED] after", "{session_id}");
    assert_eq!(output["scrollback_lines"], HISTORY_ROWS);
    assert_eq!(output["start_offset"], FRAGMENT_OFFSET);

    let entry = state.grid.vt_log_buffers.get(session_id).unwrap();
    let vt = entry.lock();
    let observed = vt.max_owned_log_rows();
    assert!(
        matches!(observed, Some(0..=1)),
        "{session_id}: {observed:?}"
    );

    // Positive control on the same registered buffer after the cold request.
    let (snapshot, _) = vt.lines_since_owned(0, usize::MAX);
    assert_eq!(snapshot.len(), HISTORY_ROWS);
    assert_eq!(vt.max_owned_log_rows(), Some(HISTORY_ROWS));
}

// Catches a full owned history snapshot for secret discovery on a one-row read.
#[tokio::test]
async fn session_output_redacts_fragments_without_full_owned_snapshot() {
    let state = test_state();
    let mcp_session = "snapshot-mcp";
    install_cold_history(&state, mcp_session);
    let mcp = call_mcp_tool(
        &state,
        "session",
        json!({"action": "output", "session_id": mcp_session,
               "from_line": FRAGMENT_OFFSET, "limit": 1}),
    )
    .await;
    assert_session_output(&state, mcp_session, mcp);

    let http_session = "snapshot-http";
    install_cold_history(&state, http_session);
    let response = build_router(state.clone(), false, true)
        .oneshot(get_localhost(&format!(
            "/sessions/{http_session}/output?format=mcp&from_line={FRAGMENT_OFFSET}&limit=1"
        )))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    assert_session_output(&state, http_session, serde_json::from_slice(&body).unwrap());
}

// Detects a measurement that bypasses the retained-output lock or counts no
// request allocations. The separate snapshot regression checks redaction.
#[cfg(not(feature = "heap-profile"))]
#[tokio::test(flavor = "current_thread")]
#[ignore = "offline performance probe; prints per-poll measurements"]
async fn retained_output_poll_cost_with_concurrent_writer() {
    use crate::mcp_http::output_poll_probe::{self, Mode};
    use std::sync::mpsc;
    use std::time::Duration;

    const PAGE: usize = HISTORY_ROWS / 2;
    const POLLS: usize = 5;
    let state = test_state();
    let mcp_session = super::mcp_initialize(&state).await;
    let router = build_router(state.clone(), false, true);
    for transport in ["mcp", "http"] {
        for mode in [Mode::Time, Mode::Allocations] {
            for index in 0..POLLS {
                let id = format!("output-cost-{transport}-{index}");
                install_cold_history(&state, &id);
                let request = if transport == "mcp" {
                    super::mcp_post_with_session(
                        "/mcp",
                        &json!({
                            "jsonrpc": "2.0", "id": 99, "method": "tools/call",
                            "params": {"name": "session", "arguments": {
                                "action": "output", "session_id": id, "from_line": PAGE, "limit": 1
                            }}
                        }),
                        &mcp_session,
                    )
                } else {
                    get_localhost(&format!(
                        "/sessions/{id}/output?format=mcp&from_line={PAGE}&limit=1"
                    ))
                };
                let writer_state = state.clone();
                let writer_id = id.clone();
                let (ready_tx, ready_rx) = mpsc::sync_channel(0);
                let (stop_tx, stop_rx) = mpsc::channel::<()>();
                let writer = std::thread::spawn(move || {
                    let entry = writer_state.grid.vt_log_buffers.get(&writer_id).unwrap();
                    let write = |vt: &mut VtLogBuffer| {
                        let before = vt.total_lines();
                        vt.process(b"writer\r\n");
                        assert!(vt.total_lines() > before);
                    };
                    write(&mut entry.lock());
                    if ready_tx.send(()).is_err() {
                        return (0, 0);
                    }
                    let (mut writes, mut contended) = (1, 0);
                    while let Err(mpsc::RecvTimeoutError::Timeout) =
                        stop_rx.recv_timeout(Duration::from_micros(250))
                    {
                        if let Some(mut vt) = entry.try_lock() {
                            // Keep the requested row retained even on a slow test host.
                            if writes < 128 {
                                write(&mut vt);
                                writes += 1;
                            }
                        } else {
                            contended += 1;
                        }
                    }
                    (writes, contended)
                });
                ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                output_poll_probe::arm(mode);
                let response = router.clone().oneshot(request).await;
                drop(stop_tx);
                let (writes, contended) = writer.join().unwrap();
                let sample = output_poll_probe::take();
                let response = response.unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                let decoded: Value = serde_json::from_slice(&body).unwrap();
                let output: Value = if transport == "mcp" {
                    assert_eq!(decoded["id"], 99);
                    serde_json::from_str(decoded["result"]["content"][0]["text"].as_str().unwrap())
                        .unwrap()
                } else {
                    decoded
                };
                assert_eq!(output["data"], "history");
                assert_eq!(output["start_offset"], PAGE);
                assert_eq!(output["scrollback_lines"], HISTORY_ROWS);
                let oldest_offset = output["oldest_offset"].as_u64().unwrap();
                assert!(oldest_offset > 0);
                if matches!(mode, Mode::Allocations) {
                    assert!(sample.calls > 0 && sample.bytes > 0);
                }
                eprintln!(
                    "output-poll {transport} {mode:?} #{index}: oldest_offset={oldest_offset} wait={:?} hold={:?} calls={} requested_bytes={} writer_writes={writes} writer_contended={contended}",
                    sample.wait, sample.hold, sample.calls, sample.bytes
                );
                state.grid.vt_log_buffers.remove(&id).unwrap();
            }
        }
    }
}

// Catches a route that no longer holds the registered VT mutex at the probe.
#[cfg(not(feature = "heap-profile"))]
#[tokio::test(flavor = "current_thread")]
async fn retained_output_poll_excludes_a_concurrent_writer() {
    use crate::mcp_http::output_poll_probe;
    use std::sync::mpsc;
    use std::time::Duration;

    const ID: &str = "output-contention";
    let state = test_state();
    install_cold_history(&state, ID);
    let writer_state = state.clone();
    let (go, start) = mpsc::channel();
    let (done, result) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let entry = writer_state.grid.vt_log_buffers.get(ID).unwrap();
        start.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(entry.try_lock().is_none(), "route must hold the VT mutex");
        done.send(()).unwrap();
        start.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut vt = entry.try_lock().expect("route must release the VT mutex");
        let before = vt.total_lines();
        vt.process(b"writer\r\n");
        assert!(vt.total_lines() > before);
    });
    let during = go.clone();
    output_poll_probe::check_after_lock(move || {
        during.send(()).unwrap();
        result.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let output = call_mcp_tool(
        &state,
        "session",
        json!({
            "action": "output", "session_id": ID, "from_line": FRAGMENT_OFFSET, "limit": 1
        }),
    )
    .await;
    go.send(()).unwrap();
    writer.join().unwrap();
    assert_eq!(output["data"], "before [REDACTED] after");
    assert_eq!(output["start_offset"], FRAGMENT_OFFSET);
}
