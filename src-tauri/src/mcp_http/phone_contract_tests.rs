//! The phone contract: generated TypeScript types and recorded wire samples.
//!
//! Rewrite both files with `TUIC_UPDATE_PHONE_CONTRACT=1` and the filter
//! `test(phone_contract)`. Review the diff: it is what a phone will receive.
use super::tests::test_state;
use super::types::{SessionInfo, VersionResponse};
use crate::phone_wire::*;
use crate::state::{AppEvent, SessionState, VT_LOG_BUFFER_CAPACITY, VtLogBuffer};
use axum::body::Body;
use axum::http::Request;
use futures_util::StreamExt;
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

const REWRITE: &str =
    "Rewrite with TUIC_UPDATE_PHONE_CONTRACT=1 and the filter test(phone_contract)";
const SID: &str = "phone-sample";

fn assert_checked_in(path: &str, expected: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path);
    if std::env::var_os("TUIC_UPDATE_PHONE_CONTRACT").is_some() {
        std::fs::write(&path, expected).unwrap();
    }
    let actual = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(actual, expected, "{REWRITE}");
}

/// The TypeScript type of one JSON schema. Panics on a keyword it does not know,
/// so that a new Rust shape cannot become a wrong type.
fn ts_type(schema: &Value, indent: usize) -> String {
    let Some(object) = schema.as_object() else {
        panic!("unsupported schema: {schema}");
    };
    if let Some(target) = object.get("$ref") {
        return target.as_str().unwrap().rsplit('/').next().unwrap().into();
    }
    if let Some(value) = object.get("const") {
        return value.to_string();
    }
    if let Some(values) = object.get("enum") {
        let values = values.as_array().unwrap();
        return values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(variants) = object.get("oneOf").or_else(|| object.get("anyOf")) {
        let variants = variants.as_array().unwrap();
        let shared = object.get("properties").is_some();
        assert!(!shared, "unsupported fields next to variants: {schema}");
        let types: Vec<_> = variants.iter().map(|v| ts_type(v, indent)).collect();
        return types.join(" | ");
    }
    match object.get("type") {
        Some(Value::Array(types)) => {
            let types: Vec<_> = types
                .iter()
                .map(|kind| {
                    let mut single = object.clone();
                    single.insert("type".into(), kind.clone());
                    ts_type(&Value::Object(single), indent)
                })
                .collect();
            types.join(" | ")
        }
        Some(Value::String(kind)) => match kind.as_str() {
            "string" => "string".into(),
            "boolean" => "boolean".into(),
            "integer" | "number" => "number".into(),
            "null" => "null".into(),
            "array" => match (object.get("prefixItems"), object.get("items")) {
                (Some(items), _) => {
                    let items = items.as_array().unwrap();
                    let items: Vec<_> = items.iter().map(|i| ts_type(i, indent)).collect();
                    format!("[{}]", items.join(", "))
                }
                (None, Some(item)) => format!("Array<{}>", ts_type(item, indent)),
                _ => panic!("unsupported array: {schema}"),
            },
            "object" => ts_object(object, indent),
            _ => panic!("unsupported type: {schema}"),
        },
        _ => panic!("unsupported schema: {schema}"),
    }
}

fn ts_object(object: &Map<String, Value>, indent: usize) -> String {
    let properties = object.get("properties").and_then(Value::as_object);
    let properties = properties.unwrap_or_else(|| panic!("unsupported map: {object:?}"));
    let required = object.get("required").and_then(Value::as_array);
    let tab = "\t".repeat(indent + 1);
    let mut out = String::from("{\n");
    for (name, field) in properties {
        if let Some(text) = field.get("description").and_then(Value::as_str) {
            out += &format!(
                "{tab}/** {} */\n",
                text.replace('\n', &format!("\n{tab} * "))
            );
        }
        let mut kind = ts_type(field, indent + 1);
        let always = required.is_some_and(|names| names.iter().any(|n| n == name));
        if !always {
            // The serializer omits an absent value; it does not send `null`.
            kind = kind.replace(" | null", "");
        }
        out += &format!("{tab}{name}{}: {kind};\n", if always { "" } else { "?" });
    }
    out + &"\t".repeat(indent) + "}"
}

fn add<T: JsonSchema>(generator: &mut SchemaGenerator) {
    generator.subschema_for::<T>();
}

fn generated_types() -> String {
    // The serialize contract makes a field optional only when the host can omit it.
    let mut generator = schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator();
    add::<VersionResponse>(&mut generator);
    add::<SessionInfo>(&mut generator);
    add::<LogStreamFrame>(&mut generator);
    add::<LogWindow>(&mut generator);
    add::<SessionCreatedEvent>(&mut generator);
    add::<SessionClosedEvent>(&mut generator);
    add::<SessionStateChangedEvent>(&mut generator);
    add::<ChatViewChangedEvent>(&mut generator);
    let mut out = String::from(
        "// Generated from the Rust phone contract (src-tauri/src/mcp_http/phone_contract_tests.rs). Do not edit.\n// biome-ignore-all format: Rust owns the generated byte format.\n",
    );
    for (name, schema) in generator.definitions() {
        out += &format!("\nexport type {name} = {};\n", ts_type(schema, 0));
    }
    out
}

// Catches: a Rust field that changes name, type or presence while the phone keeps the old type.
#[test]
fn phone_contract_types_are_current() {
    assert_checked_in("src/types/phone.gen.ts", &generated_types());
}

/// Values that differ on each run and that no client interprets.
fn settle(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields {
                match name.as_str() {
                    "child_pid" => *field = json!(4242),
                    "last_activity_ms" => *field = json!(1_800_000_000_000_u64),
                    "background_wake_origin" => *field = json!("sample-origin"),
                    _ => settle(field),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(settle),
        _ => {}
    }
}

async fn get(state: &Arc<crate::AppState>, uri: &str) -> Value {
    let response = super::build_router(state.clone(), false, true)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{uri}");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    serde_json::from_slice(&body.unwrap()).unwrap()
}

async fn next_frame(
    stream: &mut (
             impl StreamExt<
        Item = Result<
            tokio_tungstenite::tungstenite::Message,
            tokio_tungstenite::tungstenite::Error,
        >,
    > + Unpin
         ),
) -> Value {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(20), stream.next()).await;
    let text = frame
        .expect("no frame")
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn sse(event: AppEvent) -> Value {
    json!({
        "event": super::sse_routes::event_type_name_for_test(&event),
        "data": super::sse_routes::event_payload_for_test(&event),
    })
}

fn open_dialog() -> SessionState {
    SessionState {
        agent_type: Some("claude".into()),
        agent_intent: Some("Updating the parser".into()),
        awaiting_input: true,
        question_text: Some("Do you want to proceed?".into()),
        question_confident: true,
        choice_prompt: Some(crate::output_parser::ChoicePromptPayload {
            dialog_id: Some("dialog-1".into()),
            title: "Do you want to proceed?".into(),
            command: Some("make check".into()),
            options: ["Yes", "No"]
                .iter()
                .enumerate()
                .map(|(i, label)| crate::output_parser::ChoiceOption {
                    key: (i + 1).to_string(),
                    label: (*label).into(),
                    highlighted: i == 0,
                    destructive: i == 1,
                    hint: None,
                })
                .collect(),
            selection_mode: None,
            dismiss_key: Some("\u{1b}".into()),
            amend_key: None,
            header: None,
            question_index: None,
            question_count: None,
        }),
        ..Default::default()
    }
}

/// Record what a phone receives when it opens a session, loses the socket and
/// connects again with the cursor of the last frame.
///
/// Catches: a route, frame or event that changes shape, and a `?offset=` that the
/// stream ignores. `src/__tests__/phoneContract.test.ts` replays the file.
#[tokio::test]
async fn phone_contract_samples_are_current() {
    let state = test_state();
    crate::state::tests_support::insert_dummy_session(&state, SID);
    state.session_maps.session_states.insert(
        SID.into(),
        SessionState {
            agent_type: Some("claude".into()),
            ..Default::default()
        },
    );
    let mut log = VtLogBuffer::new(4, 40, VT_LOG_BUFFER_CAPACITY);
    log.process(
        b"first\r\n\x1b[1;31msecond\x1b[0m\r\nthird\r\n\x1b[38;2;1;2;3mfourth\x1b[0m\r\nfifth\r\n",
    );
    state
        .grid
        .vt_log_buffers
        .insert(SID.into(), parking_lot::Mutex::new(log));

    let mut version = get(&state, "/api/version").await;
    version["version"] = json!("sample-build");
    version["git_hash"] = json!("sample-build");
    let sessions = get(&state, "/sessions").await;
    let window = get(
        &state,
        &format!("/sessions/{SID}/output?format=log&limit=1"),
    )
    .await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = super::build_router(state.clone(), false, true);
    let server = tokio::spawn(async move {
        let service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
        axum::serve(listener, service).await.unwrap()
    });
    let connect = |uri: String| async move {
        let (stream, _) = tokio_tungstenite::connect_async(format!("ws://{address}{uri}"))
            .await
            .unwrap();
        stream
    };

    let opened = format!(
        "/sessions/{SID}/stream?format=log&offset={}",
        window["total_lines"]
    );
    let mut stream = connect(opened.clone()).await;
    let mut first = vec![next_frame(&mut stream).await, next_frame(&mut stream).await];
    let print = |text: &str| {
        let log = state.grid.vt_log_buffers.get(SID).unwrap();
        log.lock().process(text.as_bytes());
    };
    print("sixth\r\n");
    first.push(next_frame(&mut stream).await);
    let cursor = first[2]["total_lines"].clone();
    stream.close(None).await.unwrap();
    drop(stream);

    print("seventh\r\neighth\r\n");
    let resumed = format!("/sessions/{SID}/stream?format=log&offset={cursor}");
    let mut stream = connect(resumed.clone()).await;
    let second = vec![next_frame(&mut stream).await];
    drop(stream);
    server.abort();

    let events = vec![
        sse(AppEvent::SessionCreated {
            session_id: SID.into(),
            tuic_session: Some("identity-1".into()),
            cwd: Some("/work/project".into()),
            agent_type: Some("claude".into()),
            display_name: Some("Project".into()),
            parent_session: None,
        }),
        sse(AppEvent::SessionStateChanged {
            session_id: SID.into(),
            state: Arc::new(open_dialog()),
        }),
        sse(AppEvent::ChatViewChanged {
            session_id: SID.into(),
            seq: 7,
        }),
        sse(AppEvent::SessionClosed {
            session_id: SID.into(),
            reason: "closed".into(),
        }),
    ];

    let mut samples = json!({
        "version": version,
        "sessions": sessions,
        "log_window": window,
        "log_stream": [
            { "request": opened, "frames": first },
            { "request": resumed, "frames": second },
        ],
        "events": events,
    });
    settle(&mut samples);
    let text = serde_json::to_string_pretty(&samples).unwrap() + "\n";
    assert_checked_in("src/__tests__/fixtures/phone-wire.json", &text);
}

#[cfg(unix)]
fn phone_reply_fixture(
    agent: &str,
    shell: u8,
) -> (Arc<crate::AppState>, String, Arc<std::sync::Mutex<Vec<u8>>>) {
    let state = test_state();
    let sid = format!("phone-{agent}-{}", uuid::Uuid::new_v4());
    crate::test_support::agent_session(&state, &sid, shell);
    state
        .session_maps
        .session_states
        .get_mut(&sid)
        .unwrap()
        .agent_type = Some(agent.into());
    let bytes = crate::test_support::insert_recording_session(&state, &sid);
    state.session_maps.output_buffers.insert(
        sid.clone(),
        parking_lot::Mutex::new(crate::OutputRingBuffer::new(4096)),
    );
    crate::state::tests_support::apply_replay_event(
        &state,
        &AppEvent::PtyParsed {
            session_id: sid.clone(),
            parsed: json!({"type":"question", "confident":true,
            "source":"progress-blocked", "prompt_text":"Which colour?"})
            .into(),
        },
    );
    (state, sid, bytes)
}

#[cfg(unix)]
async fn phone_submit(
    state: &Arc<crate::AppState>,
    sid: &str,
    action: &str,
    revision: u64,
) -> (u16, Value) {
    phone_submit_key(state, sid, action, revision, "same-phone-tap").await
}

#[cfg(unix)]
async fn phone_submit_key(
    state: &Arc<crate::AppState>,
    sid: &str,
    action: &str,
    revision: u64,
    key: &str,
) -> (u16, Value) {
    let request = Request::post(format!("/sessions/{sid}/submit"))
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))))
        .header("host", "127.0.0.1:9876")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"input":"blue", "composer_action":action,
            "idempotency_key":key, "expected_revision":revision,
            "timeout_ms":1})
            .to_string(),
        ))
        .unwrap();
    let response = super::build_router(state.clone(), false, true)
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let receipt = serde_json::from_slice(&body)
        .unwrap_or_else(|error| panic!("{status}: {}: {error}", String::from_utf8_lossy(&body)));
    (status, receipt)
}

/// Catches: a current or stale phone question refuses text while its owner works,
/// or retrying the accepted request appends the same command twice.
#[cfg(unix)]
#[tokio::test]
async fn phone_busy_declared_reply_is_queued_once() {
    for agent in ["claude", "codex", "ego"] {
        for action in ["reply", "queue"] {
            let (state, sid, bytes) = phone_reply_fixture(agent, crate::pty::SHELL_BUSY);
            let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
            for _ in 0..2 {
                let (status, receipt) = phone_submit(&state, &sid, action, revision).await;
                assert_eq!(
                    json!({"status":status,"submitted":receipt["submitted"],"accepted":receipt["accepted"]}),
                    json!({"status":200,"submitted":true,"accepted":true}),
                    "{agent}/{action}: {receipt}"
                );
            }
            assert_eq!(
                crate::pty::queued_command_count(&state, &sid),
                1,
                "{agent}/{action}"
            );
            assert_eq!(
                *bytes.lock().unwrap(),
                b"",
                "must queue, not type into busy agent: {agent}/{action}"
            );
        }
    }
}

/// Catches: extending busy replies changes ordinary idle replies or duplicates Enter on retry.
#[cfg(unix)]
#[tokio::test]
async fn phone_idle_declared_reply_is_written_once() {
    for agent in ["claude", "codex", "ego"] {
        let (state, sid, bytes) = phone_reply_fixture(agent, crate::pty::SHELL_IDLE);
        let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
        for _ in 0..2 {
            let (status, receipt) = phone_submit(&state, &sid, "reply", revision).await;
            assert_eq!(
                (status, receipt["submitted"].clone()),
                (200, json!(true)),
                "{agent}: {receipt}"
            );
        }
        assert_eq!(*bytes.lock().unwrap(), b"\x15blue\r", "{agent}");
        assert_eq!(crate::pty::queued_command_count(&state, &sid), 0);
    }
}

/// Catches: the busy fallback erases a native draft, ignores revision or answers a native dialog.
#[cfg(unix)]
#[tokio::test]
async fn phone_busy_reply_keeps_native_input_guards() {
    for (boundary, expected) in [
        ("draft", "partial_composer"),
        ("revision", "composer_changed"),
        ("dialog", "selection_required"),
    ] {
        let (state, sid, bytes) = phone_reply_fixture("claude", crate::pty::SHELL_BUSY);
        let mut revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
        match boundary {
            "draft" => {
                let mut buffer = tuic_terminal::input_line_buffer::InputLineBuffer::new();
                buffer.feed("native draft");
                state
                    .session_maps
                    .input_buffers
                    .insert(sid.clone(), parking_lot::Mutex::new(buffer));
            }
            "revision" => revision += 1,
            "dialog" => {
                let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
                session.awaiting_input = true;
                session.question_confident = true;
                session.choice_prompt = open_dialog().choice_prompt;
            }
            _ => unreachable!(),
        }
        let (status, receipt) = phone_submit(&state, &sid, "reply", revision).await;
        assert_eq!(
            (status, receipt["reason"].clone()),
            (409, json!(expected)),
            "{boundary}: {receipt}"
        );
        assert_eq!(*bytes.lock().unwrap(), b"", "{boundary}");
        assert_eq!(
            crate::pty::queued_command_count(&state, &sid),
            0,
            "{boundary}"
        );
        if boundary == "draft" {
            assert_eq!(state.composer_snapshot(&sid)["text"], "native draft");
        }
    }
}

/// Catches: progress drops its structured yes_no kind before the phone snapshot,
/// or a plain blocked report fabricates Yes/No keys.
#[cfg(unix)]
#[tokio::test]
async fn phone_declared_question_preserves_explicit_answer_kind() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    for (question, takes_text) in [
        (None, true),
        (Some(crate::progress::ProgressQuestion::YesNo), false),
    ] {
        let (state, sid, _) = phone_reply_fixture("claude", crate::pty::SHELL_IDLE);
        let mut events = state.event_bus.subscribe();
        super::mcp_transport_ancillary::report_progress(
            &state,
            Some(&project.path().to_string_lossy()),
            crate::progress::ProgressReportInput {
                question,
                kind: crate::progress::ProgressKind::Blocked,
                text: "Which colour?".into(),
                step: None,
            },
            Some("fixture".into()),
            Some("claude"),
            Some(&sid),
            None,
        )
        .unwrap();
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        let snapshot = state.session_state_with_shell(&sid).unwrap();
        assert_eq!(
            (snapshot.awaiting_input, snapshot.question_takes_text),
            (true, takes_text)
        );
    }
}

#[cfg(unix)]
fn drain_phone_events(
    state: &Arc<crate::AppState>,
    events: &mut crate::app_event_bus::AppEventReceiver,
) {
    while let Ok(event) = events.try_recv() {
        crate::state::tests_support::apply_replay_event(state, &event);
    }
}

#[cfg(unix)]
async fn phone_answer(state: &Arc<crate::AppState>, sid: &str, yes: bool) -> (u16, Value) {
    let request = Request::post(format!("/sessions/{sid}/answer"))
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))))
        .header("host", "127.0.0.1:9876")
        .header("content-type", "application/json")
        .body(Body::from(json!({"yes":yes}).to_string()))
        .unwrap();
    let response = super::build_router(state.clone(), false, true)
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[cfg(unix)]
fn declare_phone_yes_no(state: &Arc<crate::AppState>, sid: &str, project: &std::path::Path) -> i64 {
    let mut events = state.event_bus.subscribe();
    let receipt = super::mcp_transport_ancillary::report_progress(
        state,
        Some(&project.to_string_lossy()),
        crate::progress::ProgressReportInput {
            question: Some(crate::progress::ProgressQuestion::YesNo),
            kind: crate::progress::ProgressKind::Blocked,
            text: "Use blue?".into(),
            step: None,
        },
        Some("fixture".into()),
        Some("claude"),
        Some(sid),
        None,
    )
    .unwrap();
    drain_phone_events(state, &mut events);
    receipt.id
}

/// Catches: the phone exposes Yes/No but its declared question cannot be answered.
#[cfg(unix)]
#[tokio::test]
async fn phone_declared_yes_no_answer_delivers_and_settles() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    for agent in ["claude", "codex", "ego"] {
        for yes in [true, false] {
            let (state, sid, bytes) = phone_reply_fixture(agent, crate::pty::SHELL_IDLE);
            let question = declare_phone_yes_no(&state, &sid, project.path());
            let mut events = state.event_bus.subscribe();
            let (status, receipt) = phone_answer(&state, &sid, yes).await;
            assert_eq!(
                (status, receipt),
                (200, json!({"submitted":true})),
                "{agent}/{yes}"
            );
            assert_eq!(
                String::from_utf8_lossy(&bytes.lock().unwrap())
                    .matches(if yes { "Yes" } else { "No" })
                    .count(),
                1
            );
            drain_phone_events(&state, &mut events);
            assert!(
                state
                    .session_maps
                    .session_states
                    .get(&sid)
                    .unwrap()
                    .declared_question
                    .is_none()
            );
            assert!(
                !crate::progress::ProgressStore::open()
                    .unwrap()
                    .open_questions()
                    .unwrap()
                    .iter()
                    .any(|(entry, _)| entry.id == question)
            );
        }
    }
}

/// Catches: an old queued reply is typed into and settles a replacement question.
#[cfg(unix)]
#[tokio::test]
async fn phone_queued_reply_holds_when_question_changes() {
    let (state, sid, bytes) = phone_reply_fixture("claude", crate::pty::SHELL_BUSY);
    let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
    assert_eq!(phone_submit(&state, &sid, "reply", revision).await.0, 200);
    crate::state::tests_support::apply_replay_event(
        &state,
        &AppEvent::PtyParsed {
            session_id: sid.clone(),
            parsed:
                json!({"type":"question","source":"progress-blocked","prompt_text":"Which colour?"})
                    .into(),
        },
    );
    state
        .session_maps
        .shell_states
        .get(&sid)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Relaxed);
    state
        .session_maps
        .silence_states
        .get(&sid)
        .unwrap()
        .lock()
        .confirm_idle();
    crate::pty::flush_pending_injections_blocking(&state, &sid);
    assert_eq!(
        *bytes.lock().unwrap(),
        b"",
        "a replacement with identical text is still a new question"
    );
    let queue = crate::pty::list_queued_commands(&state, &sid);
    assert_eq!(
        serde_json::to_value(&queue).unwrap()[0]["held_reason"],
        "question_changed"
    );
    assert_eq!(queue.len(), 1);
    assert!(queue[0].send_now.is_none());
    assert!(crate::pty::send_queued_command_now(&state, &sid, queue[0].id).is_err());
    assert_eq!(*bytes.lock().unwrap(), b"");
}

/// Catches: Send now delivers a queued human answer but leaves Needs you open.
#[cfg(unix)]
#[tokio::test]
async fn phone_send_now_settles_declared_question() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let (state, sid, bytes) = phone_reply_fixture("claude", crate::pty::SHELL_BUSY);
    let question = declare_phone_yes_no(&state, &sid, project.path());
    crate::pty::enqueue_user_command(&state, &sid, "blue", None).unwrap();
    let queued = crate::pty::list_queued_commands(&state, &sid);
    state
        .session_maps
        .shell_states
        .get(&sid)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Relaxed);
    state
        .session_maps
        .silence_states
        .get(&sid)
        .unwrap()
        .lock()
        .confirm_idle();
    let mut events = state.event_bus.subscribe();
    assert!(crate::pty::send_queued_command_now(&state, &sid, queued[0].id).unwrap());
    assert_eq!(
        String::from_utf8_lossy(&bytes.lock().unwrap())
            .matches("blue")
            .count(),
        1
    );
    drain_phone_events(&state, &mut events);
    assert!(
        state
            .session_maps
            .session_states
            .get(&sid)
            .unwrap()
            .declared_question
            .is_none()
    );
    assert!(
        !crate::progress::ProgressStore::open()
            .unwrap()
            .open_questions()
            .unwrap()
            .iter()
            .any(|(entry, _)| entry.id == question)
    );
}

/// Catches: the text reply reaches the PTY but its yes_no journal row stays open.
#[cfg(unix)]
#[tokio::test]
async fn phone_text_reply_settles_question_journal() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let (state, sid, bytes) = phone_reply_fixture("claude", crate::pty::SHELL_IDLE);
    let question = declare_phone_yes_no(&state, &sid, project.path());
    let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
    assert_eq!(phone_submit(&state, &sid, "reply", revision).await.0, 200);
    assert_eq!(
        String::from_utf8_lossy(&bytes.lock().unwrap())
            .matches("blue")
            .count(),
        1
    );
    assert!(
        !crate::progress::ProgressStore::open()
            .unwrap()
            .open_questions()
            .unwrap()
            .iter()
            .any(|(entry, _)| entry.id == question)
    );
}

/// Catches: queue acceptance is confused with a submitted/acknowledged agent turn.
#[cfg(unix)]
#[tokio::test]
async fn phone_busy_reply_receipt_names_queue_acceptance() {
    let (state, sid, bytes) = phone_reply_fixture("claude", crate::pty::SHELL_BUSY);
    let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
    let (status, receipt) = phone_submit(&state, &sid, "reply", revision).await;
    assert_eq!(
        json!([
            status,
            receipt["status"],
            receipt["accepted"],
            receipt["typed"],
            receipt["acknowledged"],
            receipt["queued"]
        ]),
        json!([200, "queued", true, false, false, 1])
    );
    assert_eq!(*bytes.lock().unwrap(), b"");
}

/// Catches: a stale Yes/No tap writes into a working turn or confirms a native dialog.
#[cfg(unix)]
#[tokio::test]
async fn phone_declared_yes_no_keeps_busy_and_dialog_guards() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    for agent in ["claude", "codex", "ego"] {
        for (shell, dialog, reason) in [
            (crate::pty::SHELL_BUSY, false, "agent_not_ready"),
            (crate::pty::SHELL_IDLE, true, "selection_required"),
        ] {
            let (state, sid, bytes) = phone_reply_fixture(agent, shell);
            let question = declare_phone_yes_no(&state, &sid, project.path());
            if dialog {
                let mut session = state.session_maps.session_states.get_mut(&sid).unwrap();
                session.awaiting_input = true;
                session.question_confident = true;
                session.choice_prompt = open_dialog().choice_prompt;
            }
            for yes in [true, false] {
                let (status, receipt) = phone_answer(&state, &sid, yes).await;
                assert_eq!(
                    (status, receipt["reason"].clone()),
                    (409, json!(reason)),
                    "{agent}/{yes}/{dialog}"
                );
                assert_eq!(*bytes.lock().unwrap(), b"");
                assert_eq!(crate::pty::queued_command_count(&state, &sid), 0);
                assert!(
                    crate::progress::ProgressStore::open()
                        .unwrap()
                        .open_questions()
                        .unwrap()
                        .iter()
                        .any(|(entry, _)| entry.id == question)
                );
            }
        }
    }
}

/// Catches: the idle drain forgets journal settlement, or settles an uncertain write.
#[cfg(unix)]
#[tokio::test]
async fn phone_idle_queue_settles_question_journal() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    for (agent, delivered) in [("amp", true), ("claude", false)] {
        // The legacy profile has a known write-only delivery boundary. The silent
        // Claude recorder has no VT/hook acknowledgement and must stay uncertain.
        let (state, sid, bytes) = phone_reply_fixture(agent, crate::pty::SHELL_BUSY);
        let question = declare_phone_yes_no(&state, &sid, project.path());
        crate::pty::enqueue_user_command(&state, &sid, "blue", None).unwrap();
        state
            .session_maps
            .shell_states
            .get(&sid)
            .unwrap()
            .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Relaxed);
        state
            .session_maps
            .silence_states
            .get(&sid)
            .unwrap()
            .lock()
            .confirm_idle();
        let mut events = state.event_bus.subscribe();
        crate::pty::flush_pending_injections_blocking(&state, &sid);
        drain_phone_events(&state, &mut events);
        assert_eq!(*bytes.lock().unwrap(), b"\x15blue\r", "{agent}");
        assert_eq!(crate::pty::queued_command_count(&state, &sid), 0, "{agent}");
        assert_eq!(
            state
                .session_maps
                .session_states
                .get(&sid)
                .unwrap()
                .declared_question
                .is_none(),
            delivered,
            "{agent}"
        );
        let journal_open = crate::progress::ProgressStore::open()
            .unwrap()
            .open_questions()
            .unwrap()
            .iter()
            .any(|(entry, _)| entry.id == question);
        assert_eq!(journal_open, !delivered, "{agent}");
        crate::pty::flush_pending_injections_blocking(&state, &sid);
        assert_eq!(
            *bytes.lock().unwrap(),
            b"\x15blue\r",
            "uncertain delivery is never retyped: {agent}"
        );
    }
}

#[cfg(unix)]
fn idle_phone(state: &Arc<crate::AppState>, sid: &str) {
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(crate::pty::SHELL_IDLE, std::sync::atomic::Ordering::Relaxed);
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
}

#[cfg(unix)]
fn replace_phone_question(state: &Arc<crate::AppState>, sid: &str) {
    crate::state::tests_support::apply_replay_event(state, &AppEvent::PtyParsed {
        session_id: sid.to_owned(), parsed: json!({"type":"question","source":"progress-blocked","prompt_text":"A new question?"}).into(),
    });
}

#[cfg(unix)]
fn close_phone_question(state: &Arc<crate::AppState>, sid: &str) {
    crate::state::tests_support::apply_replay_event(
        state,
        &AppEvent::PtyParsed {
            session_id: sid.to_owned(),
            parsed: json!({"type":"progress-superseded"}).into(),
        },
    );
}

/// Catches: settling or closing a question permanently strands ordinary messages or its old answer.
#[cfg(unix)]
#[tokio::test]
async fn phone_queue_keeps_messages_and_closed_question_answers_deliverable() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let mut observed = Vec::new();
    for case in [
        "after_answer",
        "after_done",
        "after_replacement_closed",
        "normal_during_replacement",
    ] {
        let (state, sid, bytes) = phone_reply_fixture("amp", crate::pty::SHELL_BUSY);
        let question = declare_phone_yes_no(&state, &sid, project.path());
        if case == "normal_during_replacement" {
            crate::pty::enqueue_user_command(&state, &sid, "blue", None).unwrap();
        } else {
            let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
            assert_eq!(phone_submit(&state, &sid, "reply", revision).await.0, 200);
        }
        if case == "after_answer" {
            crate::pty::enqueue_user_command(&state, &sid, "run the tests", None).unwrap();
            idle_phone(&state, &sid);
            let mut events = state.event_bus.subscribe();
            crate::pty::flush_pending_injections_blocking(&state, &sid);
            drain_phone_events(&state, &mut events);
            assert_eq!(*bytes.lock().unwrap(), b"\x15blue\r");
        } else {
            if case != "after_done" {
                replace_phone_question(&state, &sid);
            }
            if case != "normal_during_replacement" {
                close_phone_question(&state, &sid);
            }
        }
        idle_phone(&state, &sid);
        crate::pty::flush_pending_injections_blocking(&state, &sid);
        if case == "normal_during_replacement" {
            idle_phone(&state, &sid);
            let snapshot = state.session_state_with_shell(&sid).unwrap();
            assert_eq!(
                (snapshot.awaiting_input, snapshot.question_text.as_deref()),
                (true, Some("A new question?"))
            );
        }
        assert!(
            !crate::progress::ProgressStore::open()
                .unwrap()
                .open_questions()
                .unwrap()
                .iter()
                .any(|(entry, _)| entry.id == question),
            "delivered Q1 journal row must close even if Q2 replaced it: {case}"
        );
        observed.push(json!([
            case,
            String::from_utf8(bytes.lock().unwrap().clone()).unwrap(),
            crate::pty::queued_command_count(&state, &sid)
        ]));
    }
    assert_eq!(
        observed,
        vec![
            json!(["after_answer", "\x15blue\r\x15run the tests\r", 0]),
            json!(["after_done", "\x15blue\r", 0]),
            json!(["after_replacement_closed", "\x15blue\r", 0]),
            json!(["normal_during_replacement", "\x15blue\r", 0])
        ]
    );
}

/// Catches: one question-held answer blocks a new session submission or current human reply.
#[cfg(unix)]
#[tokio::test]
async fn phone_held_answer_does_not_block_current_question_reply() {
    for human_reply in [false, true] {
        let (state, sid, bytes) = phone_reply_fixture("amp", crate::pty::SHELL_BUSY);
        let revision = state.composer_snapshot(&sid)["revision"].as_u64().unwrap();
        assert_eq!(phone_submit(&state, &sid, "reply", revision).await.0, 200);
        replace_phone_question(&state, &sid);
        idle_phone(&state, &sid);
        assert_eq!(
            serde_json::to_value(crate::pty::list_queued_commands(&state, &sid)).unwrap()[0]["held_reason"],
            "question_changed"
        );
        assert_eq!(
            crate::pty::queued_submission_blocker(&state, &sid),
            Some("question_changed")
        );
        assert!(crate::pty::managed_mail_wake_allowed(&state, &sid));
        state
            .session_maps
            .shell_states
            .get(&sid)
            .unwrap()
            .store(crate::pty::SHELL_BUSY, std::sync::atomic::Ordering::Relaxed);
        crate::pty::enqueue_user_command(&state, &sid, "ordinary owner command", None).unwrap();
        idle_phone(&state, &sid);
        assert!(!crate::pty::managed_mail_wake_allowed(&state, &sid));
        let ordinary = crate::pty::list_queued_commands(&state, &sid)
            .into_iter()
            .find(|entry| entry.text == "ordinary owner command")
            .unwrap();
        assert!(crate::pty::remove_queued_command(&state, &sid, ordinary.id));
        let receipt = super::mcp_transport_session_agent::handle_session_submit(
            &state,
            &json!({"action":"submit", "session_id":sid, "input":"blue", "timeout_ms":1}),
            human_reply,
        )
        .await;
        assert_eq!(
            receipt["submitted"], true,
            "human_reply={human_reply}: {receipt}"
        );
        assert_eq!(*bytes.lock().unwrap(), b"\x15blue\r");
        assert_eq!(crate::pty::queued_command_count(&state, &sid), 1);
    }
}

/// Catches: a parent agent's mail closes a yes_no journal row owned by the human.
#[cfg(unix)]
#[tokio::test]
async fn phone_parent_mail_does_not_answer_human_question_journal() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let (state, sid, _) = phone_reply_fixture("claude", crate::pty::SHELL_BUSY);
    let question = declare_phone_yes_no(&state, &sid, project.path());
    state
        .session_maps
        .session_parent
        .insert(sid.clone(), "parent-agent".into());
    state.push_agent_inbox(
        &sid,
        crate::state::AgentMessage {
            id: uuid::Uuid::new_v4().to_string(),
            from_tuic_session: "parent-agent".into(),
            from_name: "parent".into(),
            content: "Continue the task".into(),
            report: None,
            timestamp: 0,
            delivered_via_channel: false,
        },
    );
    assert!(
        crate::progress::ProgressStore::open()
            .unwrap()
            .open_questions()
            .unwrap()
            .iter()
            .any(|(entry, _)| entry.id == question)
    );
}
