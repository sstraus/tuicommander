use super::*;
use crate::state::VtLogBuffer;

// Catches: canonical queries are dropped, or retried only on another output
// chunk, so a child that goes raw and silently waits never receives its replies.
#[tokio::test]
async fn canonical_queries_are_delivered_after_raw_mode_without_more_output() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "canonical-query-then-raw";
    let script = r#"import os, select, termios, time, tty
old = termios.tcgetattr(0)
assert old[3] & termios.ICANON
os.write(1, b'\x1b[?u\x1b[c\x1b[6n')
assert os.read(0, 64) == b'GO\n'
try:
    tty.setraw(0)
    start = time.monotonic()
    reply = b''
    while not reply.endswith(b'R'):
        if not select.select([0], [], [], max(0, 2 - (time.monotonic() - start)))[0]:
            break
        reply += os.read(0, 64)
finally:
    termios.tcsetattr(0, termios.TCSANOW, old)
print('\nCURSOR-RESULT:' + reply.hex())
"#;
    let mut reader = spawn_python_session(&state, sid, script);
    let silence = Arc::new(Mutex::new(SilenceState::new()));
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut query = Vec::new();
    // One-byte reads exercise escape reassembly as well as reply ordering.
    // The child's GO barrier keeps ICANON on until all queries were processed.
    while !query.ends_with(b"\x1b[6n") {
        let mut byte = [0];
        reader.read_exact(&mut byte).unwrap();
        query.extend_from_slice(&byte);
        let data = escapes.push(utf8.push(&byte));
        processor.process_chunk(&data, &silence, sid, &state);
    }
    assert!(tty_would_swallow_reply(&state, sid));
    let mut events = state.event_bus.subscribe();
    spawn_reader_thread(
        reader,
        Arc::new(AtomicBool::new(false)),
        sid.into(),
        state.clone(),
        None,
    );
    // Release the child only after every canonical query has been seen.
    state.write_pty_parts(sid, &[b"GO\n"]).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if matches!(events.recv().await.unwrap(), crate::state::AppEvent::SessionClosed { session_id, .. } if session_id == sid) {
                break;
            }
        }
    }).await.expect("PTY child did not finish its bounded reply read");
    let (output, _) = state
        .session_maps
        .output_buffers
        .get(sid)
        .unwrap()
        .lock()
        .read_last(4096);
    let output = String::from_utf8(output).unwrap();
    cleanup_session(sid, &state);
    assert!(
        output.contains("CURSOR-RESULT:1b5b3f30751b5b3f36631b5b313b3152"),
        "queued replies missing or reordered: {output:?}"
    );
    assert!(
        !output.contains("^[["),
        "canonical replies must not echo: {output:?}"
    );
}

/// Byte 16 of every grid frame header: the active Kitty keyboard flags (bits
/// 0-4) that the CanvasTerminal key encoder reads.
fn frame_keyboard_flags(state: &AppState, sid: &str) -> u8 {
    const KEYBOARD_FLAGS_OFFSET: usize = 16;
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .expect("session VT")
        .lock()
        .serialize_full_frame()[KEYBOARD_FLAGS_OFFSET]
        & 0x1f
}

async fn await_frame_keyboard_flags(state: &AppState, sid: &str, expected: u8) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while frame_keyboard_flags(state, sid) != expected {
        assert!(
            std::time::Instant::now() < deadline,
            "frame keyboard_flags stayed {:#x}, expected {expected:#x}",
            frame_keyboard_flags(state, sid)
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

// Catches: the reader strips Kitty push/pop (CSI > flags u, CSI < u) before the
// VT, so the frame keyboard_flags stay 0 and Ctrl+Enter reaches a program that
// enabled the protocol (Claude Code pushes CSI > 5 u) as plain CR; and a query
// answered from a stack other than the one the key encoder reads.
#[tokio::test]
async fn kitty_push_and_pop_reach_the_frame_flags_and_the_query_reply() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "kitty-push-pop-frame-flags";
    let script = r#"import os, select, termios, time, tty
old = termios.tcgetattr(0)
def reply():
    start = time.monotonic()
    data = b''
    while not data.endswith(b'u'):
        if not select.select([0], [], [], max(0, 5 - (time.monotonic() - start)))[0]:
            break
        data += os.read(0, 64)
    return data
try:
    tty.setraw(0)
    os.write(1, b'\x1b[>5u\x1b[?u')
    pushed = reply()
    assert os.read(0, 1) == b'P'
    os.write(1, b'\x1b[<u\x1b[?u')
    popped = reply()
    assert os.read(0, 1) == b'Q'
finally:
    termios.tcsetattr(0, termios.TCSANOW, old)
print('\nKITTY-RESULT:' + pushed.hex() + ':' + popped.hex())
"#;
    let reader = spawn_python_session(&state, sid, script);
    let mut events = state.event_bus.subscribe();
    spawn_reader_thread(
        reader,
        Arc::new(AtomicBool::new(false)),
        sid.into(),
        state.clone(),
        None,
    );
    await_frame_keyboard_flags(&state, sid, 5).await;
    state.write_pty_parts(sid, &[b"P"]).unwrap();
    await_frame_keyboard_flags(&state, sid, 0).await;
    state.write_pty_parts(sid, &[b"Q"]).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if matches!(events.recv().await.unwrap(), crate::state::AppEvent::SessionClosed { session_id, .. } if session_id == sid) {
                break;
            }
        }
    }).await.expect("PTY child did not finish its bounded reply reads");
    let (output, _) = state
        .session_maps
        .output_buffers
        .get(sid)
        .unwrap()
        .lock()
        .read_last(4096);
    let output = String::from_utf8(output).unwrap();
    cleanup_session(sid, &state);
    // CSI ? 5 u while flags 5 are pushed, CSI ? 0 u after the pop.
    assert!(
        output.contains("KITTY-RESULT:1b5b3f3575:1b5b3f3075"),
        "Kitty query replies wrong or missing: {output:?}"
    );
}

// Catches: drain_terminal_replies writing to the PTY behind the capture tap, so
// a `.tcap` cannot prove TUIC answered a query; or the reply recorded as if typed.
#[tokio::test]
async fn capture_records_the_da1_reply_in_the_reply_direction() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "capture-da1-reply";
    let scratch = tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap();
    let dir = scratch.path().join("captures");
    crate::pty_capture::set_enabled(true, Some(sid.into()), dir.clone());
    let script = r#"import os, select, termios, time, tty
old = termios.tcgetattr(0)
try:
    tty.setraw(0)
    os.write(1, b'\x1b[c')
    start = time.monotonic()
    reply = b''
    while not reply.endswith(b'c'):
        if not select.select([0], [], [], max(0, 5 - (time.monotonic() - start)))[0]:
            break
        reply += os.read(0, 64)
finally:
    termios.tcsetattr(0, termios.TCSANOW, old)
print('\nDA1-RESULT:' + reply.hex())
"#;
    let reader = spawn_python_session(&state, sid, script);
    let mut events = state.event_bus.subscribe();
    spawn_reader_thread(
        reader,
        Arc::new(AtomicBool::new(false)),
        sid.into(),
        state.clone(),
        None,
    );
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if matches!(events.recv().await.unwrap(), crate::state::AppEvent::SessionClosed { session_id, .. } if session_id == sid) {
                break;
            }
        }
    }).await.expect("PTY child did not finish its bounded reply read");
    crate::pty_capture::set_enabled(false, None, dir.clone());
    cleanup_session(sid, &state);

    let records =
        crate::pty_capture::decode(&std::fs::read(dir.join(format!("{sid}.tcap"))).unwrap())
            .unwrap();
    use crate::pty_capture::CaptureDirection;
    let joined = |direction: CaptureDirection| -> Vec<u8> {
        records
            .iter()
            .filter(|r| r.direction == direction)
            .flat_map(|r| r.data.iter().copied())
            .collect()
    };
    let output = String::from_utf8_lossy(&joined(CaptureDirection::Output)).into_owned();
    assert!(
        output.contains("DA1-RESULT:1b5b3f3663"),
        "child did not receive the DA1 reply: {output:?}"
    );
    assert_eq!(joined(CaptureDirection::Reply), b"\x1b[?6c");
    assert!(
        joined(CaptureDirection::Input).is_empty(),
        "the reply must not be recorded as input"
    );
}

/// A real PTY running `python3 -c <script>`, registered under `sid` with the
/// VT log and output buffers the reader thread needs. Returns the master reader.
fn spawn_python_session(
    state: &Arc<AppState>,
    sid: &str,
    script: &str,
) -> Box<dyn std::io::Read + Send> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let reader = pair.master.try_clone_reader().unwrap();
    let writer = pair.master.take_writer().unwrap();
    let mut command = CommandBuilder::new("python3");
    command.args(["-c", script]);
    let child = pair.slave.spawn_command(command).unwrap();
    drop(pair.slave);
    state.session_maps.sessions.insert(
        sid.into(),
        Mutex::new(PtySession {
            launch_receipt: None,
            writer: Arc::new(Mutex::new(writer)),
            master: pair.master,
            _child: child,
            paused: Arc::new(AtomicBool::new(false)),
            worktree: None,
            initial_cwd: None,
            cwd: None,
            display_name: None,
            display_name_is_custom: false,
            display_name_from_spawn: false,
            is_remote: false,
            shell: "python3".into(),
        }),
    );
    state
        .grid
        .vt_log_buffers
        .insert(sid.into(), Mutex::new(VtLogBuffer::new(24, 80, 1000)));
    state
        .session_maps
        .output_buffers
        .insert(sid.into(), Mutex::new(OutputRingBuffer::new(4096)));
    reader
}
