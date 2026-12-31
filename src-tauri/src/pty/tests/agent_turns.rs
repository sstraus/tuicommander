//! Recorded agent turns, progress, completion, and lifecycle replay.

use super::*;
#[cfg(unix)]
use tuic_ipc::paths::CanonicalPath as _;

// Catches: a real busy transition leaves the mail-wake path eligible to write
// into the active composer, which an AtomicU8-only setup cannot detect.
#[cfg(unix)]
#[test]
fn recorded_busy_turn_keeps_mail_wake_out_of_the_active_composer() {
    let sid = "recorded-busy-mail-wake";
    let state = start_recorded_busy_turn(sid);
    let written = insert_recording_session(&state, sid);
    // A busy agent parks the wake for its next idle window (see
    // repeated_mail_to_a_busy_recipient_parks_a_single_wake); it is not refused.
    assert_eq!(
        deliver_notice_to_pty(&state, sid, PEER_MAIL_WAKE),
        PtyDelivery::Queued
    );
    assert!(
        written.lock().unwrap().is_empty(),
        "busy mail wake must not reach the PTY writer"
    );
}

/// Codex CLI 0.156, captured through `/diagnostics/capture` on 2026-09-24.
/// The TUI redraws this marker through several growing cursor prefixes. Replay
/// the production chunk processor rather than the row parser alone: an open
/// intent must absorb every growing prefix before Progress sees it.
#[test]
#[cfg(unix)]
fn captured_codex_streaming_intent_emits_one_complete_marker() {
    #[cfg(not(feature = "desktop"))]
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test Tokio runtime");
    #[cfg(not(feature = "desktop"))]
    let _runtime_guard = runtime.enter();
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project");
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-streaming-intent-20260924.tcap",
    ))
    .expect("valid framed capture");
    // A capture taken before the session's grid is initialized has no recorded
    // geometry; replay it at a fixed, spacious size rather than rejecting valid
    // stream evidence before it reaches the parser.
    let (rows, cols) = capture.geometry.unwrap_or((41, 128));
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "captured-codex-streaming-intent";
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("start project watcher");
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .expect("agent session")
        .agent_type = Some("codex".into());
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .expect("agent silence state")
        .clone();
    let mut parsed_events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);

    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                std::str::from_utf8(&record.data).expect("Codex capture is UTF-8"),
                &silence,
                sid,
                &state,
            );
        }
    }

    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                Some((
                    parsed
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    parsed
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        intents,
        vec![(
            "validating the streaming capture".to_string(),
            Some("Capture test".to_string())
        )],
        "the captured growing prefixes must produce one complete intent"
    );
    let entries = crate::progress::ProgressStore::open()
        .expect("open Progress journal")
        .list(
            &project
                .path()
                .canonical_path()
                .expect("canonical project")
                .to_string_lossy(),
            &crate::progress::ProgressListInput::default(),
        )
        .expect("list Progress journal")
        .entries;
    assert!(matches!(entries.as_slice(), [entry]
        if entry.kind == crate::progress::ProgressKind::Intent
            && entry.text == "validating the streaming capture"));
}

/// Codex redraws its streaming response in place, then returns its cursor to
/// the input row. Cursor-local filtering therefore cannot see the marker.
/// This is deliberately raw VT input: CSI H moves back to the same row and
/// CSI K clears the prior render just as the captured Codex repaint stream
/// does.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn codex_cursor_away_repaint_journals_only_the_closed_intent_and_title() {
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project for ownership");

    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("register project watcher");
    let sid = "codex-narrow-streaming-intent";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .expect("agent session")
        .agent_type = Some("codex".into());
    install_test_grid(&state, sid, 16, 128, 2000);
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .expect("agent silence state")
        .clone();
    let mut parsed_events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let prefixes = [
        "Individuo",
        "Individuo la regressione dell'a capo nel terminale mobile e ripristino",
        "Individuo la regressione dell'a capo nel terminale mobile e ripristino il comportamento corretto (Accapo mobile)",
    ];

    processor.process_chunk("\x1b[?1049h", &silence, sid, &state);
    for prefix in prefixes {
        processor.process_chunk(
            &format!("\x1b[4;1H\x1b[2K• intent: {prefix}\x1b[14;3H"),
            &silence,
            sid,
            &state,
        );
    }

    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                Some((
                    parsed
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    parsed
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                ))
            }
            _ => None,
        })
        .collect();
    let text = prefixes
        .last()
        .expect("complete prefix")
        .split(" (")
        .next()
        .unwrap();
    assert_eq!(
        intents,
        vec![(text.to_string(), Some("Accapo mobile".to_string()))]
    );

    let entries = crate::progress::ProgressStore::open()
        .expect("open Progress journal")
        .list(
            &project
                .path()
                .canonical_path()
                .expect("canonical project")
                .to_string_lossy(),
            &crate::progress::ProgressListInput::default(),
        )
        .expect("list Progress journal")
        .entries;
    assert!(matches!(entries.as_slice(), [entry]
        if entry.kind == crate::progress::ProgressKind::Intent && entry.text == text));
}

/// A legacy intent need not have a title. Once its row is no longer live under
/// the cursor, the production parser must journal it rather than treating the
/// missing optional title as a streaming redraw.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn codex_cursor_away_titleless_intent_is_journaled_once() {
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project for ownership");

    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("register project watcher");
    let sid = "codex-titleless-intent";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .expect("agent session")
        .agent_type = Some("codex".into());
    install_test_grid(&state, sid, 16, 128, 2000);
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .expect("agent silence state")
        .clone();
    let mut parsed_events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let text = "Read the configuration loader";

    processor.process_chunk("\x1b[?1049h", &silence, sid, &state);
    processor.process_chunk(
        &format!("\x1b[4;1H\x1b[2K• intent: {text}\r\n"),
        &silence,
        sid,
        &state,
    );

    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                Some((
                    parsed
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    parsed
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(intents, vec![(text.to_string(), None)]);

    let entries = crate::progress::ProgressStore::open()
        .expect("open Progress journal")
        .list(
            &project
                .path()
                .canonical_path()
                .expect("canonical project")
                .to_string_lossy(),
            &crate::progress::ProgressListInput::default(),
        )
        .expect("list Progress journal")
        .entries;
    assert!(matches!(entries.as_slice(), [entry]
        if entry.kind == crate::progress::ProgressKind::Intent && entry.text == text));
}

/// A title can close an intent after it soft-wraps. The logical marker must be
/// retained when Codex returns the cursor to its composer in the same chunk.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn codex_narrow_cursor_away_intent_journals_full_text_and_title_once() {
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project for ownership");

    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("register project watcher");
    let sid = "codex-wrapped-away-intent";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .expect("agent session")
        .agent_type = Some("codex".into());
    install_test_grid(&state, sid, 16, 20, 2000);
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .expect("agent silence state")
        .clone();
    let mut parsed_events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let text = "Restore the mobile terminal line wrapping behavior";
    let title = "Mobile wrapping";

    processor.process_chunk("\x1b[?1049h", &silence, sid, &state);
    processor.process_chunk(
        &format!("\x1b[4;1H\x1b[2K• intent: {text} ({title})\x1b[14;3H"),
        &silence,
        sid,
        &state,
    );

    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                Some((
                    parsed
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    parsed
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(intents, vec![(text.to_string(), Some(title.to_string()))]);

    let entries = crate::progress::ProgressStore::open()
        .expect("open Progress journal")
        .list(
            &project
                .path()
                .canonical_path()
                .expect("canonical project")
                .to_string_lossy(),
            &crate::progress::ProgressListInput::default(),
        )
        .expect("list Progress journal")
        .entries;
    assert!(matches!(entries.as_slice(), [entry]
        if entry.kind == crate::progress::ProgressKind::Intent && entry.text == text));
}

/// At 20 columns the completed marker spans six soft-wrapped rows. The cursor
/// remains on the marker while Codex repaints it, so this exercises the grid
/// prefix path rather than parsing a hand-built logical line.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn codex_narrow_repaint_journals_only_the_closed_intent_and_title() {
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project for ownership");

    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("register project watcher");
    let sid = "codex-narrow-streaming-intent";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .expect("agent session")
        .agent_type = Some("codex".into());
    install_test_grid(&state, sid, 16, 20, 2000);
    let silence = state
        .session_maps
        .silence_states
        .get(sid)
        .expect("agent silence state")
        .clone();
    let mut parsed_events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let prefixes = [
        "Individuo",
        "Individuo la regressione dell'a capo nel terminale mobile e ripristino",
        "Individuo la regressione dell'a capo nel terminale mobile e ripristino il comportamento corretto (Accapo mobile)",
    ];

    processor.process_chunk("\x1b[?1049h", &silence, sid, &state);
    for prefix in prefixes {
        processor.process_chunk(
            &format!("\x1b[4;1H\x1b[2K• intent: {prefix}"),
            &silence,
            sid,
            &state,
        );
    }

    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                Some((
                    parsed
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    parsed
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                ))
            }
            _ => None,
        })
        .collect();
    let text = prefixes
        .last()
        .expect("complete prefix")
        .split(" (")
        .next()
        .unwrap();
    assert_eq!(
        intents,
        vec![(text.to_string(), Some("Accapo mobile".to_string()))]
    );

    let entries = crate::progress::ProgressStore::open()
        .expect("open Progress journal")
        .list(
            &project
                .path()
                .canonical_path()
                .expect("canonical project")
                .to_string_lossy(),
            &crate::progress::ProgressListInput::default(),
        )
        .expect("list Progress journal")
        .entries;
    assert!(matches!(entries.as_slice(), [entry]
        if entry.kind == crate::progress::ProgressKind::Intent && entry.text == text));
}

/// A live Codex 80-column capture. Its marker grows across an indented second
/// row while the first row repaints; only the completed title is a journal row.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn captured_codex_narrow_hard_wrap_journals_complete_intent() {
    replay_captured_codex_narrow_intent(
        "codex-narrow-progress-intent-20260925.tcap",
        "Controllo la cattura a 80 colonne e preparo la prova del journal con righe di continuazione e titolo finale",
        "Verifica stretta",
    );
}

/// A second real narrow capture exercises Ink's continuation-row repaint after
/// the first fixture exposed an early partial publication.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn captured_codex_narrow_ink_replay_journals_complete_intent() {
    replay_captured_codex_narrow_intent(
        "codex-narrow-ink-replay-20260925.tcap",
        "Verifico il secondo replay Codex a larghezza stretta dopo la correzione dei frame Ink e degli intent ancora aperti",
        "Replay finale",
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn progress_open_intent_close_matrix() {
    for ending in ["close", "kill", "exit"] {
        let (events, entries) = run_progress_intent_case_ending(
            &["\x1b[4;1H\x1b[2K• intent: Preserve the final journal entry"],
            80,
            true,
            false,
            Some(ending),
            true,
            false,
        );
        assert_eq!(
            events,
            [("Preserve the final journal entry".into(), None)],
            "{ending}"
        );
        assert_eq!(entries, ["Preserve the final journal entry"], "{ending}");
    }

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K● intent: Reviewing the streaming parser for the Progress journal\r\n  correctness guarantees (Review parser)",
        ],
        72,
        true,
        false,
    );
    assert_eq!(
        events,
        [(
            "Reviewing the streaming parser for the Progress journal correctness guarantees".into(),
            Some("Review parser".into())
        )]
    );
    assert_eq!(
        entries,
        ["Reviewing the streaming parser for the Progress journal correctness guarantees"]
    );

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K● intent: Reviewing the narrow terminal\r\n  and the Progress journal carefully\r\n  together (Narrow replay)",
        ],
        40,
        true,
        false,
    );
    assert_eq!(
        events,
        [(
            "Reviewing the narrow terminal and the Progress journal carefully together".into(),
            Some("Narrow replay".into())
        )]
    );
    assert_eq!(
        entries,
        ["Reviewing the narrow terminal and the Progress journal carefully together"]
    );

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K● intent: Inspect\n\x1b[5;1H\x1b[2K⠋ Working",
            "\x1b[5;1H\x1b[2K\x1b[4;1H\x1b[2K● intent: Inspect the auth\n\x1b[5;1H\x1b[2K⠋ Working",
            "\x1b[5;1H\x1b[2K\x1b[4;1H\x1b[2K● intent: Inspect the auth path (Auth path)\n\x1b[5;1H\x1b[2K⠋ Working",
        ],
        80,
        true,
        false,
    );
    assert_eq!(
        events,
        [("Inspect the auth path".into(), Some("Auth path".into()))]
    );
    assert_eq!(entries, ["Inspect the auth path"]);

    for chunks in [
        vec!["\x1b[4;1H\x1b[2K• intent: Read the configuration loader\x1b[14;3H"],
        vec!["\x1b[4;1H\x1b[2K• intent: Read the configuration loader\r"],
        vec!["\x1b[4;1H\x1b[2K• intent: Read the configuration loader"],
    ] {
        let (events, entries) = run_progress_intent_case(&chunks, 128, true, false);
        assert!(events.is_empty(), "cursor move or CR closed an open intent");
        assert_eq!(entries, [] as [std::string::String; 0]);
    }

    let (events, entries) = run_progress_intent_case(
        &["\x1b[4;1H\x1b[2K• intent: Restore terminal wrapping across narrow panes"],
        20,
        true,
        false,
    );
    assert!(events.is_empty(), "soft wrap closed an open intent");
    assert_eq!(entries, [] as [std::string::String; 0]);

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Read",
            "\x1b[4;1H\x1b[2K• intent: Read the configuration loader\x1b[14;3H",
            "\x1b[5;1HChecking the settings now",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events, [("Read the configuration loader".into(), None)]);
    assert_eq!(entries, ["Read the configuration loader"]);

    let (events, entries) = run_progress_intent_case(
        &["\x1b[4;1H\x1b[2K• intent: Inspect the startup path\x1b[14;3H"],
        128,
        true,
        true,
    );
    assert_eq!(events, [("Inspect the startup path".into(), None)]);
    assert_eq!(entries, ["Inspect the startup path"]);

    let (events, entries) = run_progress_intent_case_ending(
        &["\x1b[4;1H\x1b[2K• intent: Still streaming"],
        80,
        true,
        true,
        None,
        false,
        false,
    );
    assert_eq!(
        events,
        [] as [(
            std::string::String,
            std::option::Option<std::string::String>
        ); 0]
    );
    assert_eq!(entries, [] as [std::string::String; 0]);

    let (events, entries) = run_progress_intent_case_ending(
        &["\x1b[4;1H\x1b[2K• intent: Inspect a closed store (Store error)"],
        80,
        true,
        false,
        None,
        true,
        true,
    );
    assert!(
        events.is_empty(),
        "failed journal write must not publish an intent"
    );
    assert_eq!(entries, [] as [std::string::String; 0]);

    let secret = format!("ghp_{}", "A".repeat(40));
    let chunk = format!("\x1b[4;1H\x1b[2K• intent: Inspect {secret} (Secret check)");
    let (_, entries) = run_progress_intent_case(&[&chunk], 128, true, false);
    assert_eq!(entries.len(), 1);
    assert!(
        !entries[0].contains(&secret),
        "the journal persisted a secret"
    );

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect the session journal",
            "\r",
            "\n",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events, [("Inspect the session journal".into(), None)]);
    assert_eq!(entries, ["Inspect the session journal"]);

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Check the completion signal\x1b[14;3H",
            "\x1b]7770;state=idle\x07",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events, [("Check the completion signal".into(), None)]);
    assert_eq!(entries, ["Check the completion signal"]);

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Restore terminal wrapping across narrow panes",
            "\x1b[8;1HFollowing prose closes the wrapped line",
        ],
        20,
        true,
        false,
    );
    assert_eq!(
        events,
        [("Restore terminal wrapping across narrow panes".into(), None)]
    );
    assert_eq!(entries, ["Restore terminal wrapping across narrow panes"]);

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (Auth)",
            "\x1b[4;1H\x1b[2K• intent: Inspect routing (Routing)",
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (Auth)",
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (Auth)",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].0, "Inspect auth");
    assert_eq!(events[1].0, "Inspect routing");
    assert_eq!(events[2].0, "Inspect auth");
    assert_eq!(entries.len(), 3);

    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (Auth)",
            "\x1b[4;1H\x1b[2K",
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (Auth)",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events.len(), 1);
    assert_eq!(entries.len(), 1);

    let (events, entries) = run_progress_intent_case(
        &["\x1b[4;1H\x1b[2K• intent: Shell output (Ignored)"],
        128,
        false,
        false,
    );
    assert_eq!(
        events,
        [] as [(
            std::string::String,
            std::option::Option<std::string::String>
        ); 0]
    );
    assert_eq!(entries, [] as [std::string::String; 0]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn indented_prose_after_a_short_intent_is_not_a_wrap() {
    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect the auth path\r\n  Reading src/auth.rs (the entry point)",
        ],
        128,
        true,
        false,
    );
    assert_eq!(events, [("Inspect the auth path".into(), None)]);
    assert_eq!(entries, ["Inspect the auth path"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn indented_prose_after_a_soft_wrapped_intent_is_not_a_hard_wrap() {
    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect the authentication path carefully\r\n  Reading src/auth.rs (the entry point)",
        ],
        40,
        true,
        false,
    );
    assert_eq!(
        events,
        [("Inspect the authentication path carefully".into(), None)]
    );
    assert_eq!(entries, ["Inspect the authentication path carefully"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn capped_main_screen_origin_closes_a_titleless_intent() {
    let filler = "filler\r\n".repeat(10_040);
    let (events, entries) = run_progress_intent_case_grid(
        &[
            &filler,
            "\x1b[12;1H\x1b[2K• intent: Inspect capped scrollback",
            "\x1b[S",
            // The prose is only one row below the scrolled anchor. A capped
            // history_size origin leaves the old row number in place.
            "\x1b[12;1H\x1b[2KFollowing prose after the scroll",
        ],
        80,
        true,
        false,
        None,
        true,
        false,
        20,
        false,
    );
    assert_eq!(events, [("Inspect capped scrollback".into(), None)]);
    assert_eq!(entries, ["Inspect capped scrollback"]);
}

/// Bug caught: an intent that starts below the top of a scrolled screen is
/// anchored at the wrong absolute row (origin 3, screen row 3), so prose that
/// replaces it is not recognized and the intent stays open instead of closing.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn scrolled_intent_is_anchored_at_its_screen_row_plus_origin() {
    assert_eq!(
        scrolled_intent_events(&["\x1b[4;1H\x1b[2KReplacement prose"]),
        [("Inspect the scrolled start".into(), None)]
    );
}

/// Bug caught: a line break whose cursor lands exactly on the intent's last
/// row counts as breaking the line; only a cursor below it does.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn cursor_on_the_last_intent_row_after_a_line_feed_keeps_it_open() {
    assert_eq!(
        scrolled_intent_events(&["\n"]),
        [("Inspect the scrolled start".into(), None)],
        "cursor one row below the intent closes it"
    );
    assert!(
        scrolled_intent_events(&["\n\x1b[A"]).is_empty(),
        "cursor back on the intent's row keeps it open"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn narrow_intent_absorbs_three_hard_wrap_rows() {
    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K● intent: Review narrow rows and\r\n  preserve every continuation while\r\n  collecting the complete title and\r\n  journal text (Narrow complete)",
        ],
        40,
        true,
        false,
    );
    let full = "Review narrow rows and preserve every continuation while collecting the complete title and journal text";
    assert_eq!(events, [(full.into(), Some("Narrow complete".into()))]);
    assert_eq!(entries, [full]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn incomplete_narrow_title_is_not_discarded_by_the_next_intent() {
    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K● intent: Review narrow rows and\r\n  preserve every continuation while\r\n  collecting the complete title and (",
            "\r\n  Narrow complete)",
            "\r\n• intent: Begin the next step (Next)",
        ],
        40,
        true,
        false,
    );
    assert_eq!(
        events,
        [
            (
                "Review narrow rows and preserve every continuation while collecting the complete title and".into(),
                Some("Narrow complete".into())
            ),
            ("Begin the next step".into(), Some("Next".into()))
        ]
    );
    assert_eq!(
        entries,
        [
            "Begin the next step",
            "Review narrow rows and preserve every continuation while collecting the complete title and"
        ]
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn long_intent_keeps_its_title_and_truncates_only_the_journal() {
    let full = format!("{} {}", "a".repeat(380), "b".repeat(220));
    let chunk = format!(
        "\x1b[4;1H\x1b[2K• intent: {}\r\n  {} (Long)",
        "a".repeat(380),
        "b".repeat(220)
    );
    let (events, entries) = run_progress_intent_case(&[&chunk], 400, true, false);
    assert_eq!(events, [(full.clone(), Some("Long".into()))]);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].chars().count(), crate::progress::MAX_TEXT_CHARS);
    assert!(entries[0].ends_with('…'));
    assert!(full.starts_with(entries[0].trim_end_matches('…')));
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn ordinary_agent_repaint_avoids_intent_grid_scans() {
    let mut frame = String::new();
    for row in 1..=16 {
        frame.push_str(&format!("\x1b[{row};1H\x1b[2KFrame row {row}"));
    }
    INTENT_CANDIDATE_GRID_READS.with(|reads| reads.set(0));
    let (events, entries) = run_progress_intent_case(&[&frame], 80, true, false);
    assert_eq!(
        events,
        [] as [(
            std::string::String,
            std::option::Option<std::string::String>
        ); 0]
    );
    assert_eq!(entries, [] as [std::string::String; 0]);
    INTENT_CANDIDATE_GRID_READS.with(|reads| {
        assert!(
            reads.get() <= 2,
            "{} logical grid scans for a non-intent repaint",
            reads.get()
        );
    });
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn wide_soft_wrapped_intent_keeps_complete_title_and_journal() {
    let text = "review ".repeat(76).trim_end().to_string();
    let chunk = format!("\x1b[4;1H\x1b[2K• intent: {text} (Wide review)");
    let (events, entries) = run_progress_intent_case(&[&chunk], 120, true, false);
    assert_eq!(events, [(text.clone(), Some("Wide review".into()))]);
    assert_eq!(entries.len(), 1);
    assert!(text.starts_with(entries[0].trim_end_matches('…')));
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn twelve_row_soft_wrapped_intent_keeps_progress_and_title() {
    let text = "review ".repeat(68).trim_end().to_string();
    let chunk = format!("\x1b[2;1H\x1b[2K• intent: {text} (Twelve rows)");
    let (events, entries) = run_progress_intent_case(&[&chunk], 40, true, false);
    assert_eq!(events, [(text.clone(), Some("Twelve rows".into()))]);
    assert_eq!(entries.len(), 1);
    assert!(text.starts_with(entries[0].trim_end_matches('…')));
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn intent_continuation_does_not_read_below_chrome_cutoff() {
    let chunk = "\x1b[4;1H\x1b[2K• intent: Inspect the module\x1b[5;1H\x1b[2K────────────────────────────────────────\x1b[6;1H\x1b[2K❯ ";
    INTENT_CONTINUATION_GRID_READS.with(|reads| reads.set(0));
    let (events, _) = run_progress_intent_case(&[chunk], 40, true, true);
    assert_eq!(events, [("Inspect the module".into(), None)]);
    INTENT_CONTINUATION_GRID_READS.with(|reads| {
        assert_eq!(
            reads.get(),
            0,
            "chrome rows must not be read as continuations"
        );
    });
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn unclosed_title_does_not_silently_discard_prior_intent() {
    let (events, entries) = run_progress_intent_case(
        &[
            "\x1b[4;1H\x1b[2K• intent: Inspect auth (",
            "\x1b[5;1H\x1b[2K• intent: Review routing (Routing)",
        ],
        80,
        true,
        false,
    );
    assert_eq!(
        events,
        [
            ("Inspect auth".into(), None),
            ("Review routing".into(), Some("Routing".into()))
        ]
    );
    assert_eq!(entries, ["Review routing", "Inspect auth"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn repaint_below_open_intent_reads_each_continuation_once() {
    let mut frame = String::from("\x1b[1;1H\x1b[2K• intent: Inspect current state");
    for row in 2..=16 {
        frame.push_str(&format!("\x1b[{row};1H\x1b[2KFrame row {row}"));
    }
    INTENT_CONTINUATION_GRID_READS.with(|reads| reads.set(0));
    let _ = run_progress_intent_case(&[&frame], 80, true, false);
    INTENT_CONTINUATION_GRID_READS.with(|reads| {
        assert!(reads.get() <= 2, "{} continuation grid reads", reads.get());
    });

    let completed = frame.replace("Inspect current state", "Inspect current state (Current)");
    INTENT_CONTINUATION_GRID_READS.with(|reads| reads.set(0));
    let (events, _) = run_progress_intent_case(&[&completed], 80, true, false);
    assert_eq!(
        events,
        [("Inspect current state".into(), Some("Current".into()))]
    );
    INTENT_CONTINUATION_GRID_READS.with(|reads| {
        assert_eq!(reads.get(), 0, "closed title scanned continuation rows");
    });
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn silence_timer_drains_open_intent_after_idle() {
    tokio::time::pause();
    let config = tempfile::tempdir().expect("config directory");
    let _config_guard = crate::config::set_config_dir_override(config.path().to_path_buf());
    let project = tempfile::tempdir().expect("registered project");
    crate::config::replace_repositories_for_test(serde_json::json!({
        "repos": { project.path().to_string_lossy(): {} }
    }))
    .expect("register project for ownership");
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    crate::repo_watcher::start_watching(project.path().to_str().expect("UTF-8 path"), &state)
        .expect("register project watcher");
    let sid = "progress-intent-timer";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    crate::state::tests_support::set_session_cwd(
        &state,
        sid,
        project.path().to_str().expect("UTF-8 path"),
    );
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "codex");
    install_test_grid(&state, sid, 16, 80, 2000);
    let silence = test_session_silence(&state, sid);
    let mut parsed_events = state.event_bus.subscribe();
    ChunkProcessor::new(None, None).process_chunk(
        "\x1b[4;1H\x1b[2K• intent: Review idle drain",
        &silence,
        sid,
        &state,
    );
    silence.lock().last_output_at =
        std::time::Instant::now() - STARTUP_SETTLE_SILENCE - std::time::Duration::from_secs(1);
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_IDLE, Ordering::Release);
    let running = std::sync::Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state);
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);
    let intents: Vec<_> = std::iter::from_fn(|| parsed_events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed.get("type").and_then(serde_json::Value::as_str) == Some("intent") =>
            {
                parsed["text"].as_str().map(str::to_string)
            }
            _ => None,
        })
        .collect();
    assert_eq!(intents, ["Review idle drain"]);
}

/// Live idle Codex animation from brainstorming (2026-09-21). The capture
/// starts after turn completion: seed that observed protocol boundary, then
/// replay the original repaint chunks through the production reader.
#[test]
fn protocol_idle_survives_captured_codex_animation() {
    use std::sync::atomic::Ordering;

    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "codex-idle-animation-20260921.tcap",
    ))
    .unwrap();
    assert!(capture.records.len() > 1);
    let (rows, cols) = capture.geometry.unwrap();
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "idle-codex-animation";
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "codex");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    processor.process_chunk("\x1b]7770;state=idle\x07", &silence, sid, &state);
    for (index, record) in capture.records.iter().enumerate() {
        assert_eq!(
            record.direction,
            crate::pty_capture::CaptureDirection::Output
        );
        processor.process_chunk(
            std::str::from_utf8(&record.data)
                .expect("captured animation has complete UTF-8 chunks"),
            &silence,
            sid,
            &state,
        );
        assert_eq!(
            state
                .session_maps
                .shell_states
                .get(sid)
                .unwrap()
                .load(Ordering::Acquire),
            SHELL_IDLE,
            "idle animation reopened the turn at captured chunk {index}"
        );
        assert!(
            silence.lock().explicit_idle(),
            "chunk {index} erased completion"
        );
    }
    // Preserving completion must not latch idle across the next submitted turn.
    note_submitted_input(&state, sid);
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_BUSY
    );
    assert!(silence.lock().turn_started_by_input());
    assert!(!silence.lock().explicit_idle());
}

#[test]
fn historical_scenario_matrix_is_well_formed_and_fixture_backed() {
    let bytes = agent_prompt_fixture("scenario-matrix.json");
    let matrix: serde_json::Value = serde_json::from_slice(&bytes).expect("valid matrix JSON");
    let scenarios = matrix["scenarios"].as_array().expect("scenario array");
    assert!(
        scenarios
            .iter()
            .any(|scenario| scenario["agent"] == "claude")
    );
    assert!(
        scenarios
            .iter()
            .any(|scenario| scenario["agent"] == "codex")
    );

    let mut ids = std::collections::HashSet::new();
    for scenario in scenarios {
        let id = scenario["id"].as_str().expect("scenario id");
        assert!(ids.insert(id), "duplicate scenario id: {id}");
        let set = scenario["set"].as_str().expect("SET expectation");
        let clears = scenario["clear"].as_array().expect("CLEAR expectations");
        assert!(
            set == "none" || !clears.is_empty(),
            "every state SET needs at least one CLEAR path: {id}"
        );
        if scenario["source"] == "raw-fixture" {
            let fixture = scenario["fixture"].as_str().expect("raw fixture name");
            assert!(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("src/fixtures/agent_prompts")
                    .join(fixture)
                    .is_file(),
                "matrix references missing fixture: {fixture}"
            );
        }
    }
}

/// Captured from live Codex 0.157.1 (`--no-alt-screen`) and OpenCode 1.18.30
/// (`--mini`) launched through the HTTP agent route. Both kept TUIC's native
/// scrollback through startup and a resize; the Codex capture also spans an
/// approval prompt and its cancellation.
#[test]
fn live_native_scrollback_captures_never_enter_alternate_screen() {
    for fixture in [
        "codex-0.157.1-no-alt-approval-resize.tcap",
        "opencode-1.18.30-mini-resize.tcap",
    ] {
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture))
            .expect("valid live capture");
        let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
        let mut vt = VtLogBuffer::new(rows, cols, 2000);
        let mut output_count = 0;
        for record in capture.records {
            if record.direction != crate::pty_capture::CaptureDirection::Output {
                continue;
            }
            output_count += 1;
            vt.process(&record.data);
            assert!(
                !vt.is_alternate_screen(),
                "{fixture}: alternate screen entered at {} us",
                record.elapsed_us
            );
        }
        assert!(output_count > 0, "{fixture}: capture has no agent output");
    }
}

#[test]
fn opencode_mini_resize_repaint_does_not_reopen_an_idle_turn() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "opencode-1.18.30-mini-resize.tcap",
    ))
    .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "opencode-mini-resize";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "opencode");
    install_test_grid(&state, sid, rows, cols, 2000);
    let mut processor = ChunkProcessor::new(None, None);
    let mut resize_output = Vec::new();
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        if record.elapsed_us < 10_000_000 {
            processor.process_chunk(
                std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
                &silence,
                sid,
                &state,
            );
        } else {
            resize_output.push(record);
        }
    }
    assert!(
        !resize_output.is_empty(),
        "fixture must contain SIGWINCH repaint"
    );
    silence.lock().force_idle_unconfirmed();
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_IDLE, std::sync::atomic::Ordering::Release);
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .resize(32, 100);
    silence.lock().on_resize();
    let mut rx = state.event_bus.subscribe();
    for record in resize_output {
        processor.process_chunk(
            std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
            &silence,
            sid,
            &state,
        );
        assert_eq!(
            state
                .session_maps
                .shell_states
                .get(sid)
                .unwrap()
                .load(std::sync::atomic::Ordering::Acquire),
            SHELL_IDLE,
            "resize-only output must not mark OpenCode busy"
        );
    }
    while let Ok(event) = rx.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = event {
            assert!(
                parsed["type"] != "shell-state" || parsed["state"] != "busy",
                "resize emitted a BUSY edge: {parsed}"
            );
        }
    }
}

/// OpenCode 1.18.30 `--mini` has no composer frame, so the framed adapter read
/// every screen as Unknown: the queue deferred `idle_unconfirmed` forever and the
/// shell stayed busy after the turn (#1299-3ce1). Replays two live captures, wide
/// and 64 columns (the narrow one drops the `ctrl+p cmd` hint and runs a tool).
/// Catches an adapter that cannot see the turn at all, and one that reads Ready
/// while the turn still runs and would type the queue into it.
#[test]
fn opencode_mini_turn_captures_read_working_then_ready() {
    for fixture in [
        "opencode-1.18.30-mini-turn.tcap",
        "opencode-1.18.30-mini-narrow-tool-turn.tcap",
    ] {
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture))
            .expect("valid live capture");
        let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
        let mut vt = VtLogBuffer::new(rows, cols, 2000);
        let mut submitted = false;
        let mut after_submit = Vec::new();
        for record in capture.records {
            match record.direction {
                crate::pty_capture::CaptureDirection::Input => {
                    submitted |= record.data == b"\r";
                }
                crate::pty_capture::CaptureDirection::Output => {
                    vt.process(&record.data);
                    if submitted {
                        after_submit.push(detect_agent_screen_activity(
                            Some("opencode"),
                            &vt.screen_rows(),
                        ));
                    }
                }
                // Fixture replays carry no emulator replies.
                crate::pty_capture::CaptureDirection::Reply => {}
            }
        }
        let first_working = after_submit
            .iter()
            .position(|activity| *activity == AgentScreenActivity::Working)
            .unwrap_or_else(|| panic!("{fixture}: the running turn never read Working"));
        let last_working = after_submit
            .iter()
            .rposition(|activity| *activity == AgentScreenActivity::Working)
            .unwrap();
        assert!(
            !after_submit[..first_working].contains(&AgentScreenActivity::Ready),
            "{fixture}: Ready between the submit and the first Working frame"
        );
        assert!(
            !after_submit[first_working..=last_working].contains(&AgentScreenActivity::Ready),
            "{fixture}: Ready while the turn was still running"
        );
        assert_eq!(
            after_submit.last(),
            Some(&AgentScreenActivity::Ready),
            "{fixture}: the finished turn must read Ready; screen: {:#?}",
            vt.screen_rows()
        );
    }
}

/// The user-visible failure: a command queued on OpenCode while it works never
/// reached the composer, because the finished turn was never recognised as
/// Ready and the busy shell never went idle. Replays the live turn through the
/// production reader path, then lets the silence timer run.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn queued_command_drains_after_a_captured_opencode_mini_turn() {
    queued_command_drains_after("opencode-1.18.30-mini-turn.tcap").await;
}

/// Catches: at 30 columns a session that is never ready, or an answer with the words of a
/// permission dialog that keeps the queue closed.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn queued_command_drains_after_a_captured_opencode_turn_at_30_columns() {
    queued_command_drains_after("opencode-2.5.1-mini-dialog-words-30-columns-3907.tcap").await;
}

#[cfg(unix)]
async fn queued_command_drains_after(fixture: &str) {
    tokio::time::pause();
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture))
        .expect("valid live capture");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "opencode-mini-queue";
    let (state, silence) = chunk_trace_state(sid);
    {
        // The recording writer uses a shell child, not the captured agent.
        // The explicitly seeded identity models a configured launch preset.
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("opencode".into());
        session.agent_type_from_run_config = true;
    }
    install_test_grid(&state, sid, rows, cols, 2000);
    // Captured agent output owns this recording composer; the shell
    // child is only its PTY holder, not a foreground-detection scenario.
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .spawn_root_role = crate::state::SpawnRootRole::DirectProgram;
    let bytes = insert_recording_session(&state, sid);
    // The turn is running when the user queues: the Enter of its own prompt
    // left the shell busy, as observed live (`shell-state` stayed `busy`).
    state
        .session_maps
        .shell_states
        .get(sid)
        .unwrap()
        .store(SHELL_BUSY, std::sync::atomic::Ordering::Release);
    assert_eq!(
        enqueue_user_command(&state, sid, "resume queued work", None)
            .unwrap()
            .queued,
        1
    );

    let mut processor = ChunkProcessor::new(None, None);
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                std::str::from_utf8(&record.data).expect("UTF-8 terminal output"),
                &silence,
                sid,
                &state,
            );
        }
    }
    assert_eq!(
        silence.lock().cached_screen_activity,
        AgentScreenActivity::Ready,
        "the reader must classify the finished turn as Ready"
    );
    // The emulator answers the capture's own terminal queries through the
    // writer during replay; only what is written after that is the queue drain.
    let replayed = bytes.lock().unwrap().len();
    // Production satisfies the foreground probe from a process snapshot that
    // shows nothing left under the agent; the test has no process tree.
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.background_probe_satisfied_turn_epoch = Some(session.turn_epoch);
    }
    {
        let mut silence = silence.lock();
        let settled = std::time::Instant::now() - std::time::Duration::from_secs(60);
        silence.last_output_at = settled;
        silence.last_chunk_at = settled;
        silence.screen_ready_pending_since = Some(settled);
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);

    for _ in 0..300 {
        if bytes.lock().unwrap().ends_with(b"\r") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        String::from_utf8(bytes.lock().unwrap()[replayed..].to_vec()).unwrap(),
        "\u{15}resume queued work\r",
        "the Ready screen must release the queue into the composer"
    );
}

// Catches: a Claude launched from a shell that paints its Ready composer and
// status-line HUD but never returns the tab to idle, so tuic-remote shows the
// blue activity dot for hours on an agent nobody is driving (story 1864-23d0).
// The capture is a reconstruction of session pe-1 on a remote daemon: bytes
// are real, chunk boundaries and geometry are approximated.
#[test]
fn captured_claude_launch_from_shell_returns_idle_at_its_ready_composer() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "claude-2.1.294-remote-startup-idle-20261013.tcap",
    ))
    .expect("valid recorded Claude launch");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let sid = "claude-launch-idle";
    let (state, silence) = chunk_trace_state(sid);
    install_test_grid(&state, sid, rows, cols, 2000);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("claude".into());
        session.agent_type_from_run_config = true;
    }
    record_submitted_line(&state, sid, "claude".into(), 0);
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    for record in capture.records {
        let text = utf8.push(&record.data);
        let text = escapes.push(&text);
        processor.process_chunk(&text, &silence, sid, &state);
    }
    let activity = silence.lock().cached_screen_activity;
    assert_eq!(
        activity,
        AgentScreenActivity::Ready,
        "{:?}",
        silence.lock().evidence
    );
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_probe_satisfied_turn_epoch = Some(1);
    let _ = try_timer_idle_transition(&state, &silence, sid, activity, Some("claude"), Some(1));
    silence.lock().screen_ready_pending_since =
        Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
    assert!(
        try_timer_idle_transition(&state, &silence, sid, activity, Some("claude"), Some(1))
            .transitioned,
        "the recorded Ready composer must release the launch BUSY: {:?}",
        silence.lock().evidence
    );
}

// Catches: a submitted Goose turn retaining Protocol busy after its real reply
// and ready composer, blocking the next submission until protocol-stale.
#[test]
fn captured_goose_submitted_turn_returns_idle_without_protocol_stale() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "goose-1.49.0-submitted-turn-20261012.tcap",
    ))
    .expect("valid recorded Goose turn");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let sid = "goose-submitted-turn";
    let (state, silence) = chunk_trace_state(sid);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("goose".into());
        session.agent_type_from_run_config = true;
    }
    install_test_grid(&state, sid, rows, cols, 2000);
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut input = String::new();
    for record in capture.records {
        match record.direction {
            crate::pty_capture::CaptureDirection::Input => {
                if record.data == b"\r" {
                    record_submitted_line(&state, sid, std::mem::take(&mut input), 0);
                    assert_eq!(
                        state
                            .session_maps
                            .session_states
                            .get(sid)
                            .unwrap()
                            .turn_epoch,
                        1
                    );
                    assert_eq!(
                        state
                            .session_maps
                            .shell_states
                            .get(sid)
                            .unwrap()
                            .load(Ordering::Acquire),
                        SHELL_BUSY
                    );
                } else {
                    input.push_str(std::str::from_utf8(&record.data).unwrap());
                }
            }
            crate::pty_capture::CaptureDirection::Output => {
                let text = utf8.push(&record.data);
                let text = escapes.push(&text);
                processor.process_chunk(&text, &silence, sid, &state);
            }
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    let activity = silence.lock().cached_screen_activity;
    assert_eq!(activity, AgentScreenActivity::Ready);
    // Catches: the repeated `> prompt` row read as the composer, so the answer below it is
    // cut from the phone screen and from the report to a parent (#3890-a070).
    let screen = state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .screen_rows();
    let composer = crate::chrome::find_agent_chrome_cutoff(&screen, Some("goose")).unwrap();
    assert!(
        screen[..composer]
            .iter()
            .any(|row| row.trim_end() == "ZEBRA-7: 10 + 7 = 17.")
    );
    assert!(
        !screen[..composer]
            .iter()
            .any(|row| row.contains("Enter to send"))
    );
    // A byte replay has no agent process tree. Supply only the independent
    // foreground probe's quiet result; busy/idle evidence comes from replay.
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_probe_satisfied_turn_epoch = Some(1);
    assert!(
        !try_timer_idle_transition(&state, &silence, sid, activity, Some("goose"), Some(1))
            .transitioned
    );
    // Advance the Ready debounce, never the five-minute stale deadline.
    silence.lock().screen_ready_pending_since =
        Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
    assert!(
        try_timer_idle_transition(&state, &silence, sid, activity, Some("goose"), Some(1))
            .transitioned,
        "the recorded Ready composer must release the submitted turn: {:?}",
        silence.lock().evidence
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE
    );
    record_submitted_line(&state, sid, "What is 30+12?".into(), 0);
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .turn_epoch,
        2
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_BUSY
    );
}

/// goose 1.49.0, captured live (#699-c6e0): the composer footer is on screen and
/// nothing is running, so the session must read Ready. Without this the OSC 133
/// busy bit set once by the long-lived `goose session` command survives for the
/// whole process and the tab never leaves "working".
#[test]
fn goose_idle_capture_reads_ready() {
    let screen = replay_final_screen(&agent_prompt_fixture("goose-1.49.0-idle.tcap"));
    assert_eq!(
        detect_agent_screen_activity(Some("goose"), &screen),
        AgentScreenActivity::Ready,
        "screen: {screen:#?}"
    );
}

/// The same session mid-turn. The spinner glyph cycles `◐◓◒` and the message
/// beside it is whimsical, so the assertion rests on the interrupt hint — the
/// one part of that row goose is not free to reword without changing what it
/// offers the user.
#[test]
fn goose_mid_turn_capture_reads_working() {
    let screen = replay_final_screen(&agent_prompt_fixture("goose-1.49.0-mid-turn.tcap"));
    assert_eq!(
        detect_agent_screen_activity(Some("goose"), &screen),
        AgentScreenActivity::Working,
        "screen: {screen:#?}"
    );
}

/// goose 1.49.0, captured live after Ctrl+C mid-turn (#1301-87fd): the composer
/// placeholder becomes `Interrupted, what should goose work on instead?` and the
/// `Enter to send` hint is gone. Catches the bug where the screen read Unknown, so
/// agent_state stayed working forever after an interrupt.
#[test]
fn goose_interrupted_capture_reads_ready() {
    let screen = replay_final_screen(&agent_prompt_fixture("goose-1.49.0-interrupted.tcap"));
    assert_eq!(
        detect_agent_screen_activity(Some("goose"), &screen),
        AgentScreenActivity::Ready,
        "screen: {screen:#?}"
    );
}

/// The two false-ready fixtures only prove anything while their Ready runs
/// still outlast `AGENT_READY_CONFIRM`: that is what made the pre-fix code
/// declare idle mid-turn (measured 2026-09-14 at f9803b00^: 1.552 s and
/// 1.567 s of stable Ready were enough). If a later change to
/// `detect_codex_screen_activity` shortened those runs below the threshold,
/// `codex_0154_false_ready_real_captures_stay_protocol_busy` would keep
/// passing while proving nothing, which is the same "green by absence" trap as
/// a skipped test.
///
/// This is also the measurement the 2026-09-13 audit of this story got wrong.
/// It timed the FIRST Ready transient — 233 ms and 143 ms — and concluded from
/// it that no capture could ever produce the RED. The longest run is 7.6 s and
/// 7.5 s. Pin the number so nobody has to take it on trust again.
#[test]
fn the_false_ready_fixtures_still_hold_ready_long_enough_to_matter() {
    for name in [
        "codex-0.154-mid-turn-false-ready.tcap",
        "codex-0.154-background-terminal-false-ready.tcap",
    ] {
        let longest = longest_ready_run_us(&agent_prompt_fixture(name), 63, 160);
        assert!(
            std::time::Duration::from_micros(longest) >= AGENT_READY_CONFIRM,
            "{name}: longest Ready run is {:.3}s, under AGENT_READY_CONFIRM, \
             so this fixture can no longer reproduce the false idle",
            longest as f64 / 1e6
        );
    }
}

#[test]
fn codex_0154_false_ready_real_captures_stay_protocol_busy() {
    for (fixture, variant) in [
        (
            "codex-0.154-mid-turn-false-ready.tcap",
            "background terminal running",
        ),
        (
            "codex-0.154-background-terminal-false-ready.tcap",
            "Enter to select",
        ),
    ] {
        assert_codex_false_ready_capture(fixture, variant);
    }
}

/// Real Codex 0.154 `codex exec` PTY transcript captured by the #746 runtime
/// proof. The framed fixture preserves the source transcript byte-for-byte:
/// `codex-pty.typescript` SHA-256
/// f935c77442e3c7e1d29f336021cc5c882c9e855bc43cd87e1a141430713a2124.
/// Its notify payload SHA-256 was
/// 5895c3bb3f9223af1409a6ca2c941d7881bd5ce8d92c5031f6470eb0e48fdf14.
#[test]
fn codex_0154_runtime_hook_idle_reaches_the_pty_state_machine() {
    let bytes = agent_prompt_fixture("codex-0.154-runtime-hook-idle.tcap");
    let capture = crate::pty_capture::decode_capture(&bytes).expect("valid framed capture");
    assert_eq!(capture.geometry, None, "typescript did not record geometry");
    assert_eq!(
        capture.records.len(),
        1,
        "transcript is one observed PTY write"
    );
    assert_eq!(capture.records[0].data.len(), 53_289);
    assert!(
        capture.records[0]
            .data
            .ends_with(b"\x1b]7770;state=idle\x1b\\"),
        "runtime transcript lost its terminal OSC 7770 idle marker"
    );

    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "codex-0154-runtime-hook-idle";
    agent_session(&state, session_id, SHELL_BUSY);
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(session_id)
            .unwrap();
        session.agent_type = Some("codex".into());
        session.hook_instrumented = true;
    }
    install_test_grid(&state, session_id, 24, 80, 2000);
    let silence = test_session_silence(&state, session_id);
    let mut processor = ChunkProcessor::new(None, None);
    for record in capture.records {
        let chunk = std::str::from_utf8(&record.data).expect("captured Codex PTY is UTF-8");
        processor.process_chunk(chunk, &silence, session_id, &state);
    }

    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(session_id)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE
    );
    let silence = silence.lock();
    assert!(silence.native_state_received());
    assert!(
        silence.native_state.activity().is_none(),
        "completion-only capture cannot disable busy adapters"
    );
    assert!(silence.explicit_idle());
}

/// #745-8ff1 AC6(c): a Codex `notify` turn-complete ends in a Protocol-rank
/// idle — and the two halves of that path actually meet.
///
/// Both halves were already covered, separately, and that was the gap.
/// `codex_0154_runtime_hook_idle_reaches_the_pty_state_machine` proves those
/// bytes close the turn, from a real capture. `generated_assets_have_protocol_and_ownership_markers`
/// proves the shipped script mentions the right strings. Neither proves the
/// sequence the script *prints* is the sequence the state machine *accepts*:
/// change the `printf` and both stay green while every Codex turn silently
/// stops closing. So this test takes the literal out of the shipped artifact,
/// decodes it the way `/bin/sh printf` would, and feeds the result to the real
/// `ChunkProcessor` — nothing here restates the escape sequence by hand.
///
/// Running the script is deliberately not how this is done. It resolves its own
/// tty from `$PPID` and writes there, so there is nothing to capture, and a
/// freshly written executable pays a code-signing scan on macOS (AGENTS.md).
#[test]
fn codex_notify_turn_complete_emits_the_idle_bytes_the_state_machine_accepts() {
    let dir = tempfile::TempDir::new_in(crate::test_support::test_temp_root()).unwrap();
    crate::agent_hook_launch::regenerate_launch_assets(dir.path()).unwrap();
    if cfg!(windows) {
        assert!(
            !dir.path().join("agent-hooks/codex-notify.sh").exists(),
            "native Windows must not generate the POSIX notify artifact"
        );
        return;
    }
    let script = std::fs::read_to_string(dir.path().join("agent-hooks/codex-notify.sh"))
        .expect("codex notify script must be generated");

    // Exactly one arm may emit, and it must be the turn-complete one: a notify
    // for any other event must not close the turn.
    assert_eq!(
        script.matches("7770;state=idle").count(),
        1,
        "only the agent-turn-complete arm may emit idle"
    );
    let emit_at = script.find("7770;state=idle").unwrap();
    let case_at = script
        .find(r#""type":"agent-turn-complete""#)
        .expect("script must match the agent-turn-complete payload");
    assert!(
        case_at < emit_at,
        "the idle emit must sit inside the agent-turn-complete case arm"
    );

    // Pull the printf literal out of the artifact instead of restating it.
    let start = script
        .find("printf '")
        .expect("script must printf a marker")
        + "printf '".len();
    let end = start
        + script[start..]
            .find('\'')
            .expect("unterminated printf literal");
    let decoded = script[start..end]
        .replace("\\033", "\x1b")
        .replace("\\\\", "\\");

    // That exact byte sequence, through the real chunk path, must close a turn
    // a hook-busy is holding — the thing AC6(c) actually asserts.
    let state = crate::state::tests_support::make_test_app_state();
    let session_id = "codex-notify-turn-complete";
    agent_session(&state, session_id, SHELL_BUSY);
    {
        let mut session = state
            .session_maps
            .session_states
            .get_mut(session_id)
            .unwrap();
        session.agent_type = Some("codex".into());
        session.hook_instrumented = true;
    }
    install_test_grid(&state, session_id, 24, 80, 2000);
    let silence = test_session_silence(&state, session_id);
    silence.lock().note_explicit_state(SHELL_BUSY, true);
    assert!(
        silence.lock().hook_busy(),
        "precondition: a Protocol-rank hook busy is holding the turn"
    );

    let mut processor = ChunkProcessor::new(None, None);
    processor.process_chunk(&decoded, &silence, session_id, &state);
    // A Codex idle frame requests the stop; the timer confirms it (#3160-8006).
    assert!(silence.lock().codex_stop_requested_at.is_some());
    settle_codex_stop(&state, session_id);

    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(session_id)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE,
        "the notify script's own bytes must drive the session idle"
    );
    let silence = silence.lock();
    assert!(
        silence.explicit_idle(),
        "idle must be Protocol rank, not screen"
    );
    assert!(!silence.hook_busy());
}

/// grok in `screen_mode = "minimal"` — the mode it is actually run in —
/// replayed byte-for-byte off a live 1.0.5 session (40x120, one full turn:
/// prompt → thinking → answer → ready).
///
/// This is the whole grok chain in one assertion, because every link of it
/// has failed independently:
///   1. the foreground binary reports as `grok-1.0.5` (a resolved symlink),
///      and an exact-match table answers `None` — no `agent_type`, so
///      `session_is_agent` is false and NOTHING can ever be typed into the
///      composer: no peer message, no orchestrator mail wake;
///   2. minimal mode draws no composer box, so a boxed-prompt matcher never
///      fires `Ready` and the session stays BUSY for the whole process;
///   3. `completed` needs the `suggest:` marker to survive the chrome trim.
///
/// Ready must be the LAST verdict and Working must have occurred: a screen
/// adapter that only ever answers `Unknown` leaves `idle_confirmed` false,
/// which reads as "idle" to `agent_state` but blocks `should_inject_now` —
/// the mismatch that burns the orchestrator wake budget permanently.
#[test]
fn grok_minimal_capture_reaches_ready_and_declares_completion() {
    use crate::state::VtLogBuffer;

    assert_eq!(classify_agent("grok-1.0.5"), Some("grok"));
    assert!(has_ready_screen_adapter(classify_agent("grok-1.0.5")));

    let bytes = agent_prompt_fixture("grok-1.0.5-minimal-turn.tcap");
    let mut vt_log = VtLogBuffer::new(40, 120, 2000);
    let mut parser = crate::output_parser::OutputParser::new();
    let mut saw_working = false;
    let mut last_activity = AgentScreenActivity::Unknown;
    let mut suggested = None;

    for record in crate::pty_capture::decode(&bytes).expect("valid capture") {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let mut changed = vt_log.process(&record.data);
        let screen = vt_log.screen_rows();
        if let Some(cutoff) = crate::chrome::find_chrome_cutoff(&screen) {
            changed.retain(|row| row.row_index < cutoff);
        }
        for event in parser.parse_clean_lines(&changed, true) {
            if let ParsedEvent::Suggest { items } = event {
                suggested = Some(items);
            }
        }
        match detect_agent_screen_activity(Some("grok"), &screen) {
            AgentScreenActivity::Unknown => {}
            activity => {
                saw_working |= activity == AgentScreenActivity::Working;
                last_activity = activity;
            }
        }
    }

    assert!(
        saw_working,
        "grok's turn-status spinner must mark the session working, or a busy \
             turn reads as idle and a peer message is typed into a live composer"
    );
    assert_eq!(
        last_activity,
        AgentScreenActivity::Ready,
        "the bare `❯` composer row of minimal mode must end the turn Ready"
    );
    assert_eq!(
        suggested.as_deref(),
        Some(
            &[
                "Altra richiesta".to_string(),
                "Fermati".to_string(),
                "Ripeti il conteggio".to_string(),
            ][..]
        ),
        "the `suggest:` marker must survive the chrome trim — it is the only \
             thing that promotes grok from `idle` to `completed`"
    );
}

/// Replay a whole directory of real `.tcap` captures through the production
/// composition and report what the detection pipeline made of them.
///
/// Ignored by default: the corpus is whatever the operator recorded through
/// `POST /diagnostics/capture`, and those files hold real session content —
/// prompts, source, paths — so they are deliberately NOT committed. This is a
/// measurement harness, not a regression test. What it surfaces becomes
/// either a code fix or a single committed fixture, chosen deliberately.
///
/// ```text
/// TUIC_CAPTURE_CORPUS="$HOME/Library/Application Support/com.tuic.commander/captures" \
///   cargo test -p tuicommander detection_over_capture_corpus -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs a capture corpus; see TUIC_CAPTURE_CORPUS"]
fn detection_over_capture_corpus() {
    let Ok(dir) = std::env::var("TUIC_CAPTURE_CORPUS") else {
        panic!("set TUIC_CAPTURE_CORPUS to a directory of .tcap/.raw captures");
    };
    let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .expect("readable corpus directory")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("tcap" | "raw")
            )
            .then_some(path)
        })
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "corpus held no captures");

    for path in &paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = std::fs::read(path).expect("readable capture");
        let Ok(records) = crate::pty_capture::decode(&bytes) else {
            println!("{name:<42} UNDECODABLE");
            continue;
        };
        if records.is_empty() {
            println!("{name:<42} empty");
            continue;
        }

        let (events, stats) = replay_capture_measured(&bytes, false);
        let fail_open = if stats.ticks_with_content == 0 {
            0.0
        } else {
            100.0 * stats.ticks_without_cutoff as f64 / stats.ticks_with_content as f64
        };
        println!(
            "\n{name}\n  {:>6} out / {:>4} in records, {:>7} bytes | rows offered {:>6}, \
                 trimmed {:>6} | no-cutoff {:>5.1}% of {} content ticks",
            stats.output_records,
            stats.input_records,
            stats.bytes,
            stats.rows_offered,
            stats.rows_trimmed,
            fail_open,
            stats.ticks_with_content,
        );

        let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
        for event in &events {
            let kind = serde_json::to_value(event)
                .ok()
                .and_then(|v| v["type"].as_str().map(str::to_string))
                .unwrap_or_else(|| "?".to_string());
            *kinds.entry(kind).or_default() += 1;
        }
        if kinds.is_empty() {
            println!("  events: none");
        } else {
            let rendered: Vec<String> = kinds.iter().map(|(k, n)| format!("{k}×{n}")).collect();
            println!("  events: {}", rendered.join(", "));
        }

        // Awaiting is sticky by construction: whatever SETs it owns nothing
        // until something retracts it. Walk the sequence and report the
        // badge a tab would still be rendering at the end of the capture.
        let mut awaiting: Option<String> = None;
        let mut sets = 0usize;
        let mut clears = 0usize;
        for event in &events {
            match event {
                ParsedEvent::Question { prompt_text, .. } => {
                    sets += 1;
                    awaiting = Some(prompt_text.clone());
                }
                ParsedEvent::QuestionCleared | ParsedEvent::UserInput { .. } => {
                    clears += usize::from(awaiting.take().is_some());
                }
                _ => {}
            }
        }
        match awaiting {
            Some(prompt) => {
                println!("  awaiting: {sets} set / {clears} cleared → STILL SET at end: {prompt:?}")
            }
            None if sets > 0 => println!("  awaiting: {sets} set / {clears} cleared → clear"),
            None => {}
        }
    }
}

/// Screens the fixtures do not contain: a choice dialog, an Ink question
/// footer, a status-line HUD BELOW the input box, and a slash menu. Each is
/// fed through the real `process_chunk`; the assertion is the set of event
/// types the session observes.
///
/// The HUD case is criterion 1's real subject: rows under the input-box
/// separator must never reach a parser, and moving the cutoff earlier must
/// not change that verdict in either direction.
#[test]
fn chunk_path_scenarios_emit_the_same_events() {
    // (name, screen bytes, slash_mode, expected event types in order)
    let scenarios: &[(&str, &str, bool, &[&str])] = &[
        (
            "choice dialog",
            "\x1b[2J\x1b[HDo you want to make this edit to CLAUDE.md?\r\n\
                 \x20\u{276f} 1. Yes\r\n\
                 \x20\x20 2. Yes, allow all edits\r\n\
                 \x20\x20 3. No\r\n",
            false,
            &["choice-prompt", "shell-state"],
        ),
        (
            "ink question footer",
            "\x1b[2J\x1b[HEnter to select \u{b7} \u{2191}/\u{2193} to navigate \u{b7} Esc to cancel\r\n",
            false,
            &["question", "shell-state"],
        ),
        (
            // A rate-limit line ABOVE the input box: real agent output, the
            // cutoff must keep it.
            "output above the input box",
            "\x1b[2J\x1b[HError: rate_limit_error\r\n\
                 \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\r\n\
                 \u{276f}\r\n\
                 \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\r\n\
                 [Opus 5] 5h: 0% | $15.48\r\n",
            false,
            &["rate-limit", "shell-state"],
        ),
        (
            // The SAME status line, with nothing above the box. Everything
            // that changed is chrome, so nothing may be parsed.
            "status line below the input box only",
            "\x1b[2J\x1b[H\r\n\
                 \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\r\n\
                 \u{276f}\r\n\
                 \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\r\n\
                 Error: rate_limit_error\r\n",
            false,
            &[],
        ),
        (
            "slash menu",
            "\x1b[2J\x1b[H\u{276f} /rev\r\n\
                 \x20 /review    Review a pull request\r\n\
                 \x20 /revert    Undo the last change\r\n",
            true,
            &["slash-menu"],
        ),
    ];

    let mut mismatches: Vec<String> = Vec::new();
    let mut observed: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, screen, slash_on, expected) in scenarios {
        let sid = "chunk-scenario";
        let (state, silence) = chunk_trace_state(sid);
        if *slash_on {
            state
                .session_maps
                .slash_mode
                .insert(sid.to_string(), std::sync::atomic::AtomicBool::new(true));
        }
        settle_startup_grace(&silence);
        let mut rx = state.event_bus.subscribe();
        let mut cp = ChunkProcessor::new(None, None);
        cp.process_chunk(screen, &silence, sid, state.as_ref());
        let mut kinds: Vec<String> = Vec::new();
        while let Ok(evt) = rx.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = evt {
                kinds.push(
                    parsed
                        .get("type")
                        .and_then(|t| t.as_str())
                        .unwrap_or("?")
                        .to_string(),
                );
            }
        }
        observed.push((*name, kinds.clone()));
        if kinds != *expected {
            mismatches.push(format!("{name:?}: expected {expected:?}, got {kinds:?}"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "chunk-path scenarios changed:\n  {}\nfull trace: {observed:?}",
        mismatches.join("\n  ")
    );
}

/// `find_chrome_cutoff` fails OPEN: no anchor means NO trim. A screen with
/// no input box must therefore still deliver every changed row to the
/// parsers — the failure mode of moving the cutoff earlier is turning that
/// "parse everything" into "parse nothing".
#[test]
fn no_chrome_anchor_still_parses_every_row() {
    let sid = "chunk-no-cutoff";
    let (state, silence) = chunk_trace_state(sid);
    let mut rx = state.event_bus.subscribe();
    let mut cp = ChunkProcessor::new(None, None);

    // Plain scrolling output: no separator, no prompt, no input box at all.
    let screen = "\x1b[2J\x1b[HError: rate_limit_error\r\n";
    let refs: Vec<String> = {
        use crate::state::VtLogBuffer;
        let mut vt = VtLogBuffer::new(41, 128, 2000);
        vt.process(screen.as_bytes());
        vt.screen_rows()
    };
    let borrowed: Vec<&str> = refs.iter().map(String::as_str).collect();
    assert!(
        crate::chrome::find_chrome_cutoff(&borrowed).is_none(),
        "precondition: this screen has no chrome anchor"
    );

    settle_startup_grace(&silence);
    cp.process_chunk(screen, &silence, sid, state.as_ref());
    let mut kinds = Vec::new();
    while let Ok(evt) = rx.try_recv() {
        if let crate::state::AppEvent::PtyParsed { parsed, .. } = evt {
            kinds.push(
                parsed
                    .get("type")
                    .and_then(|t| t.as_str())
                    .unwrap_or("?")
                    .to_string(),
            );
        }
    }
    assert!(
        kinds.iter().any(|k| k == "rate-limit"),
        "a cutoff of None must mean parse everything, got {kinds:?}"
    );
}

/// Repeatable CPU measurement for the chunk path. Ignored by default —
/// run with `cargo test --lib -- --ignored --nocapture bench_chunk_path`.
///
/// Per-session setup (`make_test_app_state`) costs milliseconds and would
/// swamp the measurement, so it is hoisted out of the timed region: the
/// loop reuses one session and replays the capture into it, which is also
/// what a long-lived agent tab actually does.
#[test]
#[ignore = "benchmark: run explicitly with --nocapture"]
fn bench_chunk_path_replay() {
    const ITERATIONS: u32 = 200;
    for (fixture, agent) in [
        ("grok-1.0.5-minimal-turn.tcap", "grok"),
        ("claude-plan-picker.raw", "claude"),
        ("claude-quoted-ink-footer.tcap", "claude"),
    ] {
        let bytes = agent_prompt_fixture(fixture);
        let chunks: Vec<Vec<u8>> = crate::pty_capture::decode(&bytes)
            .expect("valid capture")
            .into_iter()
            .filter(|r| r.direction == crate::pty_capture::CaptureDirection::Output)
            .map(|r| r.data)
            .collect();
        let total_bytes: usize = chunks.iter().map(Vec::len).sum();

        let sid = "chunk-bench";
        let (state, silence) = chunk_trace_state(sid);
        if let Some(mut entry) = state.session_maps.session_states.get_mut(sid) {
            entry.agent_type = Some(agent.into());
        }
        let mut rx = state.event_bus.subscribe();
        let mut cp = ChunkProcessor::new(None, None);
        let mut utf8_buf = Utf8ReadBuffer::new();
        let mut esc_buf = EscapeAwareBuffer::new();

        let mut run = |cp: &mut ChunkProcessor,
                       utf8_buf: &mut Utf8ReadBuffer,
                       esc_buf: &mut EscapeAwareBuffer| {
            for chunk in &chunks {
                let utf8_data = utf8_buf.push(chunk);
                let esc_data = esc_buf.push(&utf8_data);
                let _ = cp.process_chunk(&esc_data, &silence, sid, state.as_ref());
            }
            while rx.try_recv().is_ok() {}
        };

        // Warm the lazy_static regexes and the grid allocations.
        for _ in 0..3 {
            run(&mut cp, &mut utf8_buf, &mut esc_buf);
        }
        // Report the MINIMUM, not the mean: this machine runs many parallel
        // builds, and a mean is dominated by scheduler interference. The
        // fastest observed replay is the one least contaminated by it.
        let mut best = std::time::Duration::MAX;
        let mut total = std::time::Duration::ZERO;
        for _ in 0..ITERATIONS {
            let start = std::time::Instant::now();
            run(&mut cp, &mut utf8_buf, &mut esc_buf);
            let elapsed = start.elapsed();
            best = best.min(elapsed);
            total += elapsed;
        }
        eprintln!(
            "BENCH {fixture}: {ITERATIONS} x {} chunks / {total_bytes} B \
                 = min {:.3} ms, mean {:.3} ms per replay ({:.3} us per chunk at min)",
            chunks.len(),
            best.as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0 / f64::from(ITERATIONS),
            best.as_secs_f64() * 1e6 / chunks.len() as f64,
        );
    }
}

/// Catches: a newly committed capture or a changed state/question decision escapes
/// the small hand-picked baseline. The filesystem walk of `src-tauri/` is authoritative,
/// including crate fixtures; it needs no Git index, so replicas without one run it too.
#[test]
fn replay_oracle_all_committed_tcap_preserves_chunk_decisions() {
    replay_oracle_corpus(false);
}

/// The whole corpus, including the multi-megabyte captures (about 60 s on the CI
/// Linux runner). Explicit only: `scripts/replay-oracle.sh` runs it, no master
/// validation or release CI does.
#[test]
#[ignore = "full corpus replay, run explicitly through scripts/replay-oracle.sh"]
fn replay_oracle_full_corpus_preserves_chunk_decisions() {
    replay_oracle_corpus(true);
}

/// Captures above this size replay only in the full corpus run. The two 3-4 MB
/// grok hook captures alone are 60% of the corpus bytes. A capture above the cap
/// still needs its recorded golden to exist, so a new large capture cannot be
/// committed unrecorded.
const REPLAY_ORACLE_QUICK_BYTES: u64 = 40_000;

fn replay_oracle_corpus(full: bool) {
    use serde_json::json;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    fn collect_captures(
        dir: &std::path::Path,
        root: &std::path::Path,
        extension: &str,
        out: &mut Vec<String>,
    ) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                let name = path.file_name().unwrap().to_string_lossy();
                if !matches!(name.as_ref(), "target" | ".tmp" | "node_modules") {
                    collect_captures(&path, root, extension, out);
                }
            } else if path.extension().is_some_and(|ext| ext == extension) {
                let relative = path.strip_prefix(root).unwrap();
                out.push(
                    relative
                        .components()
                        .map(|c| c.as_os_str().to_str().expect("UTF-8 fixture path"))
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    let mut fixtures = Vec::new();
    collect_captures(&root.join("src-tauri"), root, "tcap", &mut fixtures);
    fixtures.sort();
    assert!(!fixtures.is_empty(), "empty corpus cannot establish parity");
    for fixture in fixtures.clone() {
        let agent = [
            "claude", "codex", "grok", "goose", "opencode", "agy", "pi", "amp", "cursor", "droid",
            "ego",
        ]
        .into_iter()
        .find(|agent| {
            std::path::Path::new(&fixture)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(agent)
                || fixture.contains(&format!("/{agent}-"))
        })
        .or_else(|| {
            // These controlled printf recordings declare the parser under test,
            // not the identity of a live agent (see each capture's provenance).
            match std::path::Path::new(&fixture).file_name()?.to_str()? {
                "softwrap-question-1977-24.tcap" => Some("ego"),
                "softwrap-spaces-1977-24.tcap" | "softwrap-spaces-1977-64.tcap" => Some("shell"),
                _ => None,
            }
        })
        .unwrap_or_else(|| panic!("{fixture}: declare capture's agent before recording a golden"));
        if !full
            && std::fs::metadata(root.join(&fixture)).unwrap().len() > REPLAY_ORACLE_QUICK_BYTES
        {
            let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/fixtures/replay_oracle/captures")
                .join(format!("{fixture}.jsonl"));
            assert!(
                golden.exists(),
                "{fixture}: no recorded golden; run scripts/replay-oracle.sh regenerate"
            );
            continue;
        }
        let capture =
            crate::pty_capture::decode_capture(&std::fs::read(root.join(&fixture)).unwrap())
                .unwrap();
        let sid = "replay-oracle";
        let (state, silence) = chunk_trace_state(sid);
        set_test_agent(&state, sid, agent);
        let (rows, cols) = capture.geometry.unwrap_or((41, 128));
        state
            .grid
            .vt_log_buffers
            .get(sid)
            .unwrap()
            .lock()
            .resize(rows, cols);
        let mut rx = state.event_bus.subscribe();
        let mut cp = ChunkProcessor::new(None, None);
        let mut utf8 = Utf8ReadBuffer::new();
        let mut escapes = EscapeAwareBuffer::new();
        let scenario_path = root.join(&fixture).with_extension("scenario.json");
        let mut trace = vec![json!({"fixture":fixture,"agent":agent,"geometry":[rows,cols]})];
        for (record_index, record) in capture.records.iter().enumerate() {
            if record.direction != crate::pty_capture::CaptureDirection::Output {
                // New scenario captures also preserve the real submit boundary.
                // Keep legacy output-only goldens unchanged; use the production
                // input FSM and state transitions rather than hand-setting busy.
                if scenario_path.exists() {
                    crate::mcp_http::session::apply_input_bookkeeping(
                        &state,
                        sid,
                        std::str::from_utf8(&record.data).expect("UTF-8 scenario input"),
                    );
                }
                continue;
            }
            let text = utf8.push(&record.data);
            let escaped = escapes.push(&text);
            let clean: &str = &escaped;
            let _ = cp.process_chunk(clean, &silence, sid, &state);
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        crate::state::tests_support::apply_replay_event(&state, &event);
                        if let crate::state::AppEvent::PtyParsed { parsed, .. } = event {
                            trace.push(json!({"record":record_index,"event":*parsed}));
                        }
                    }
                    Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                    Err(error) => panic!("{fixture}: replay lost events: {error}"),
                }
            }
            let snapshot = state.session_state_with_shell(sid).unwrap();
            trace.push(json!({"record":record_index,"state": {
                "shell":state.session_maps.shell_states.get(sid).unwrap().load(std::sync::atomic::Ordering::Acquire),
                "agent":snapshot.agent_state,"awaiting":snapshot.awaiting_input,
                "question":snapshot.question_text,"confident":snapshot.question_confident,
                "last_question":cp.last_question_text,"choice_sig":cp.last_choice_prompt_sig,
                "fullscreen":cp.terminal_mode.is_fullscreen(),
            }}));
        }
        trace.push(
            json!({"ring_len":state.session_maps.output_buffers.get(sid).unwrap().lock().len()}),
        );
        if scenario_path.exists() {
            let scenario: serde_json::Value = serde_json::from_slice(
                &std::fs::read(&scenario_path).expect("read capture scenario"),
            )
            .expect("valid capture scenario");
            assert_eq!(
                scenario["agent"], agent,
                "{fixture}: scenario agent mismatch"
            );
            let expected = scenario["expected_states"]
                .as_array()
                .expect("scenario expected_states must be an array");
            crate::replay_oracle::assert_expected_states(&fixture, expected, &trace);
        }
        // Independent scenarios observe the original stream, including repeated
        // coarse states. Only the drift trace is compressed for review.
        let trace = crate::replay_oracle::state_changes(trace);
        crate::replay_oracle::assert_golden(
            &std::path::Path::new("captures").join(format!("{fixture}.jsonl")),
            &trace,
        );
    }
    // After the loop, so `regenerate` can first write the trace of a new capture.
    // Catches missing traces and orphan traces without a duplicate manifest.
    let captures = root.join("src-tauri/src/fixtures/replay_oracle/captures");
    let mut traces = Vec::new();
    collect_captures(&captures, &captures, "jsonl", &mut traces);
    let mut trace_fixtures: Vec<_> = traces
        .iter()
        .map(|path| path.strip_suffix(".jsonl").unwrap())
        .collect();
    trace_fixtures.sort_unstable();
    assert_eq!(fixtures, trace_fixtures, "capture/trace path sets differ");
}

/// Catches: a native ego recovery frame being ignored and leaving hours of false working state.
#[test]
fn ego_recovery_frame_reaches_session_stream() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "ego-recovery";
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, 24, 80, 1000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut events = state.event_bus.subscribe();
    processor.process_chunk("\x1b]7770;ego-recovery={\"phase\":\"waiting\",\"next_attempt_ms\":1792100000000,\"attempt\":3}\x07", &silence, sid, &state);
    let recovery = std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
        crate::state::AppEvent::PtyParsed { parsed, .. }
            if parsed["type"] == "provider-recovery" =>
        {
            Some(parsed)
        }
        _ => None,
    });
    assert_eq!(recovery.unwrap()["recovery"]["attempt"], 3);
}

/// Catches: recovery bypassing agent ownership or surviving explicit lifecycle clears.
#[test]
fn ego_recovery_rejects_foreign_agents_and_preserves_wire_order() {
    for (agent, frame, expected) in [
        ("codex", "", 0),
        ("ego", "\x1b]7770;ego-recovery=clear\x07", 2),
        ("ego", "\x1b]7770;state=busy\x07", 2),
        ("ego", "\x1b]7770;state=idle\x07", 2),
        ("ego", "\x1b]133;A\x07", 2),
    ] {
        let state = crate::state::tests_support::make_test_app_state();
        let sid = "recovery-order";
        agent_session(&state, sid, SHELL_BUSY);
        set_test_agent(&state, sid, agent);
        install_test_grid(&state, sid, 24, 80, 1000);
        let silence = test_session_silence(&state, sid);
        let mut processor = ChunkProcessor::new(None, None);
        let mut events = state.event_bus.subscribe();
        let input = format!(
            "\x1b]7770;ego-recovery={{\"phase\":\"retrying\",\"next_attempt_ms\":null,\"attempt\":1}}\x07{frame}"
        );
        processor.process_chunk(&input, &silence, sid, &state);
        let recovery: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                crate::state::AppEvent::PtyParsed { parsed, .. }
                    if parsed["type"] == "provider-recovery" =>
                {
                    Some(parsed)
                }
                _ => None,
            })
            .collect();
        assert_eq!(recovery.len(), expected, "{agent} {frame:?}");
        if expected == 2 {
            assert!(recovery[1]["recovery"].is_null());
        }
    }
}

/// Catches: a normal ego turn inventing recovery clears without a recovery frame.
#[test]
fn ego_recovery_clean_lifecycle_emits_no_recovery_events() {
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("ego-clean-lifecycle-1902.tcap"))
            .expect("real clean producer capture");
    let (rows, cols) = capture.geometry.unwrap();
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "clean-ego-lifecycle";
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut events = state.event_bus.subscribe();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                &String::from_utf8_lossy(&record.data),
                &silence,
                sid,
                &state,
            );
        }
    }
    let parsed: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. } => Some(parsed),
            _ => None,
        })
        .collect();
    assert!(parsed.iter().any(|event| event["type"] == "shell-state"));
    assert!(
        !parsed
            .iter()
            .any(|event| event["type"] == "provider-recovery")
    );
}

/// Catches: a follow-up ego turn reported completed/idle for its whole length
/// because the previous turn's `suggest:` row, still on screen, is re-parsed as
/// a fresh suggestion of the new turn (#2924-b811). The capture is a live ego
/// 0.4.5 session: turn 1 ends with a suggest line, turn 2 is submitted and
/// works for 1m28s before its own suggest line.
#[test]
fn ego_followup_turn_is_not_completed_by_previous_turn_suggest() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-followup-stale-suggest-2924.tcap",
    ))
    .expect("live ego capture");
    // The capture began after launch, so it carries no geometry; the session
    // was created with the default 24x80.
    let (rows, cols) = capture.geometry.unwrap_or((24, 80));
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "ego-followup-stale-suggest";
    agent_session(&state, sid, SHELL_IDLE);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut suggests_seen = 0;
    let mut composer_ready = false;
    let mut turn_two_submitted = false;
    let mut mid_turn_two = None;
    for record in capture.records {
        let text = String::from_utf8_lossy(&record.data).into_owned();
        match record.direction {
            crate::pty_capture::CaptureDirection::Input => {
                if composer_ready && text.ends_with('\r') {
                    note_submitted_input(&state, sid);
                    turn_two_submitted = suggests_seen == 1;
                }
            }
            crate::pty_capture::CaptureDirection::Output => {
                if text.contains("suggest: [") {
                    suggests_seen += 1;
                    if suggests_seen == 2 {
                        break;
                    }
                }
                processor.process_chunk(&text, &silence, sid, &state);
                composer_ready |= text.contains("gpt-6-sol");
                if turn_two_submitted && text.contains("sleep") {
                    mid_turn_two = state.session_state_with_shell(sid);
                }
            }
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    let working = mid_turn_two.expect("turn two produced output before its own suggest");
    assert_eq!(
        (
            working.shell_state.as_deref(),
            working.agent_state.as_deref(),
            working.suggested_actions.as_ref(),
            silence.lock().completion_declared(),
        ),
        (Some("busy"), Some("working"), None, false)
    );
}

/// Catches: the stale-suggest floor also swallowing the follow-up turn's OWN
/// end-of-turn `suggest:` row, leaving the ego tab busy forever (#2924-b811).
#[test]
fn ego_followup_turn_own_suggest_still_declares_completion() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-followup-stale-suggest-2924.tcap",
    ))
    .expect("live ego capture");
    let (rows, cols) = capture.geometry.unwrap_or((24, 80));
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "ego-followup-own-suggest";
    agent_session(&state, sid, SHELL_IDLE);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut suggests_seen = 0;
    let mut composer_ready = false;
    for record in capture.records {
        let text = String::from_utf8_lossy(&record.data).into_owned();
        match record.direction {
            crate::pty_capture::CaptureDirection::Input => {
                if composer_ready && text.ends_with('\r') {
                    note_submitted_input(&state, sid);
                }
            }
            crate::pty_capture::CaptureDirection::Output => {
                processor.process_chunk(&text, &silence, sid, &state);
                composer_ready |= text.contains("gpt-6-sol");
                if text.contains("suggest: [") {
                    suggests_seen += 1;
                    if suggests_seen == 2 {
                        break;
                    }
                }
            }
            // Fixture replays carry no emulator replies.
            crate::pty_capture::CaptureDirection::Reply => {}
        }
    }
    assert_eq!(suggests_seen, 2, "capture holds turn two's own suggest row");
    assert!(
        silence.lock().completion_declared(),
        "turn two's own suggest row must declare completion"
    );
}

/// Catches: real ego output framing or interleaved input losing recovery transitions.
#[test]
fn ego_recovery_recorded_producer_replays_wait_retry_clear() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-provider-recovery-1902.tcap",
    ))
    .expect("real producer capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "recorded-ego-recovery";
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut events = state.event_bus.subscribe();
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                &String::from_utf8_lossy(&record.data),
                &silence,
                sid,
                &state,
            );
        }
    }
    let phases: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed["type"] == "provider-recovery" =>
            {
                Some(
                    parsed["recovery"]["phase"]
                        .as_str()
                        .unwrap_or("clear")
                        .to_string(),
                )
            }
            _ => None,
        })
        .collect();
    let waiting = phases
        .iter()
        .position(|phase| phase == "waiting")
        .expect("waiting snapshot");
    let retrying = phases
        .iter()
        .position(|phase| phase == "retrying")
        .expect("retrying snapshot");
    assert!(waiting < retrying, "{phases:?}");
    assert!(
        phases[retrying + 1..].iter().any(|phase| phase == "clear"),
        "{phases:?}"
    );
    // The additive field is recorded from the native producer too, not only
    // supplied as a hand-written protocol example.
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(
        "ego-provider-recovery-cause-3671.tcap",
    ))
    .expect("native extended recovery capture");
    for record in capture.records {
        if record.direction == crate::pty_capture::CaptureDirection::Output {
            processor.process_chunk(
                &String::from_utf8_lossy(&record.data),
                &silence,
                sid,
                &state,
            );
        }
    }
    let causes: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            crate::state::AppEvent::PtyParsed { parsed, .. }
                if parsed["type"] == "provider-recovery" =>
            {
                parsed["recovery"]["cause"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        causes,
        vec!["the provider is temporarily unavailable or the network failed"]
    );
}

/// Catches a stale ego intent/title when generic chrome trimming hides a newer
/// marker below a historical separator or submitted prompt.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn ego_second_recorded_intent_replaces_context_and_title_1964() {
    let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture("ego-intent-1964.tcap"))
        .expect("real ego capture");
    let (rows, cols) = capture.geometry.expect("recorded geometry");
    let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
    state.config.write().progress_tracking = false;
    let sid = "ego-intent-1964";
    crate::state::tests_support::insert_dummy_session(&state, sid);
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, rows, cols, 2000);
    let silence = test_session_silence(&state, sid);
    let mut receiver = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut intents = Vec::new();
    for record in capture.records {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        processor.process_chunk(
            std::str::from_utf8(&record.data).expect("UTF-8 capture"),
            &silence,
            sid,
            &state,
        );
        while let Ok(event) = receiver.try_recv() {
            if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event
                && parsed["type"] == "intent"
            {
                intents.push((
                    parsed["text"].as_str().unwrap().to_string(),
                    parsed["title"].as_str().map(str::to_string),
                ));
            }
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let expected = "Recording the second real ego intent while preserving its wrapped title";
    assert_eq!(
        intents.last(),
        Some(&(expected.to_string(), Some("Latest task".to_string()))),
        "latest Intent event drives desktop tab title; all events: {intents:?}"
    );
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .agent_intent
            .as_deref(),
        Some(expected),
        "the context bar and remote/mobile snapshots read accumulated session intent"
    );
    assert!(
        intents.iter().any(
            |(text, title)| text == "Checking the initial recorded ego task"
                && title.as_deref() == Some("Initial task")
        ),
        "the first marker must also be observed"
    );
}

// Catches: a hook idle followed by Stop-hook spinner repaints discards parsed choices.
#[test]
fn recorded_claude_suggest_survives_stop_hook_idle_then_spinner() {
    let sid = "claude-suggest-2029";
    let (state, silence) = assert_recorded_claude_suggestions(
        "claude-suggest-stop-hooks-2029.tcap",
        Some(&["Reply alpha", "Reply beta"]),
    );
    let mut events = state.event_bus.subscribe();
    // Submission consumes the real published list. A subsequent timer/poll must
    // not resurrect the retained payload from before the Stop hooks settled.
    note_submitted_input(&state, sid);
    emit_pending_suggest_if_idle(&state, &silence, sid);
    while let Ok(event) = events.try_recv() {
        crate::state::tests_support::apply_replay_event(&state, &event);
    }
    assert!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .suggested_actions
            .is_none()
    );
}

// Catches: a full Claude repaint republishes the first turn instead of its latest choices.
#[test]
fn recorded_claude_latest_suggest_replaces_repainted_history() {
    assert_recorded_claude_suggestions(
        "claude-suggest-two-turns-2029.tcap",
        Some(&["Test another marker", "Test the 💬 prefix", "Done testing"]),
    );
}

// Catches: a response without choices resurrects the consumed historical marker.
#[test]
fn recorded_claude_reply_without_suggest_keeps_consumed_history_cleared() {
    assert_recorded_claude_suggestions("claude-suggest-consumed-2029.tcap", None);
}

/// Catches: the native ego title closure leaking following prose into the
/// accumulated intent consumed by desktop CONTEXT and remote/mobile snapshots.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn ego_recorded_joined_intent_ends_at_title_closure_2060() {
    for (fixture, expected, title, trailing) in [
        (
            "ego-intent-joined-2060.tcap",
            "Verifying joined title closure",
            "Intent boundary",
            "This sentence must remain ordinary output after the title.",
        ),
        (
            "ego-intent-aside-wrap-2060.tcap",
            "Checking (local) configuration and preserving the full description while the terminal wraps an intentionally long title across physical rows without promoting the earlier aside into metadata",
            "Configuration review across wrapped physical rows",
            "Following prose remains ordinary output.",
        ),
    ] {
        // Catches: a physical-row aside replacing the real title or swallowing its hard/soft wrap.
        let capture = crate::pty_capture::decode_capture(&agent_prompt_fixture(fixture))
            .expect("read-only native ego ring capture");
        let (rows, cols) = capture.geometry.expect("observed geometry");
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        state.config.write().progress_tracking = false;
        let sid = "ego-intent-2060";
        crate::state::tests_support::insert_dummy_session(&state, sid);
        agent_session(&state, sid, SHELL_BUSY);
        set_test_agent(&state, sid, "ego");
        install_test_grid(&state, sid, rows, cols, 2000);
        let silence = test_session_silence(&state, sid);
        let mut receiver = state.event_bus.subscribe();
        let mut processor = ChunkProcessor::new(None, None);
        let mut intents = Vec::new();
        for record in capture.records {
            processor.process_chunk(
                std::str::from_utf8(&record.data).expect("UTF-8 capture"),
                &silence,
                sid,
                &state,
            );
            while let Ok(event) = receiver.try_recv() {
                if let crate::state::AppEvent::PtyParsed { parsed, .. } = &event
                    && parsed["type"] == "intent"
                {
                    intents.push((
                        parsed["text"].as_str().unwrap().to_string(),
                        parsed["title"].as_str().map(str::to_string),
                    ));
                }
                crate::state::tests_support::apply_replay_event(&state, &event);
            }
        }
        assert_eq!(
            intents.last(),
            Some(&(expected.to_string(), Some(title.to_string())))
        );
        assert_eq!(
            state
                .session_maps
                .session_states
                .get(sid)
                .unwrap()
                .agent_intent
                .as_deref(),
            Some(expected)
        );
        let vt = state.grid.vt_log_buffers.get(sid).unwrap();
        let vt = vt.lock();
        let visible = vt
            .lines()
            .iter()
            .map(|line| line.text())
            .chain(vt.screen_rows())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            visible.contains(trailing),
            "trailing prose must remain in terminal output: {visible}"
        );
    }
}

/// Catches: real Windows CONOUT$ hook OSC is dropped at reader boundaries,
/// or its confident awaiting badge survives the recorded prompt/idle settlement.
#[test]
fn windows_conpty_recorded_hook_state_roundtrip() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../reports/agent-hooks/fixtures/windows-conpty-2631");
    for case in ["bel-inherit", "bel-pipe", "st-inherit", "st-pipe"] {
        let bytes = std::fs::read(root.join(case).join("conpty.bin")).unwrap();
        let frames = std::fs::read_to_string(root.join(case).join("frames.tsv")).unwrap();
        let recorded: Vec<&[u8]> = frames
            .lines()
            .map(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                let offset: usize = fields[1].parse().unwrap();
                let length: usize = fields[2].parse().unwrap();
                &bytes[offset..offset + length]
            })
            .collect();
        assert_eq!(recorded.concat(), bytes, "{case}: complete reader frames");
        // Bytewise includes splits inside ESC ], the state payload, BEL and
        // ESC backslash. Coalescing exercises SET/CLEAR in one production read.
        for (schedule, chunks) in [
            ("recorded", recorded),
            ("bytewise", bytes.chunks(1).collect()),
            ("coalesced", vec![bytes.as_slice()]),
        ] {
            let sid = "windows-conpty-replay";
            let (state, silence) = chunk_trace_state(sid);
            let mut receiver = state.event_bus.subscribe();
            let mut processor = ChunkProcessor::new(None, None);
            let mut utf8 = Utf8ReadBuffer::new();
            let mut escape = EscapeAwareBuffer::new();
            let mut transitions = Vec::new();
            let mut previous = false;
            for chunk in chunks {
                let data = escape.push(utf8.push(chunk));
                let clean: &str = &data;
                processor.process_chunk(clean, &silence, sid, &state);
                while let Ok(event) = receiver.try_recv() {
                    crate::state::tests_support::apply_replay_event(&state, &event);
                    let session = state.session_maps.session_states.get(sid).unwrap();
                    if session.awaiting_input != previous {
                        if session.awaiting_input {
                            assert!(session.question_confident, "{case}/{schedule}");
                        }
                        transitions.push(session.awaiting_input);
                        previous = session.awaiting_input;
                    }
                }
            }
            // Independent oracle: the captured write-request is busy, awaiting,
            // prompt, idle. It contains one wait and its native settlement.
            assert_eq!(transitions, [true, false], "{case}/{schedule}");
            assert_eq!(
                state
                    .session_maps
                    .shell_states
                    .get(sid)
                    .unwrap()
                    .load(Ordering::Relaxed),
                SHELL_IDLE,
                "{case}/{schedule}: recorded idle must settle busy"
            );
        }
    }
}

// Catches: a receipt split over two PTY reads (a hook writes one frame per
// 768-byte piece) loses its card, or a repeated piece frame corrupts it.
#[tokio::test]
async fn structured_payload_split_across_reads_keeps_its_card() {
    let sid = "claude-split-card-2634";
    let (state, mut processor) = recorded_question_state(sid, "claude", 40, 120);
    let silence = test_session_silence(&state, sid);
    let receipts = recorded_claude_question_receipts("ask-multiselect");
    for receipt in receipts.iter().filter(|r| {
        matches!(
            r["hook_event_name"].as_str(),
            Some("UserPromptSubmit" | "PreToolUse")
        )
    }) {
        let frames = recorded_owner_hook_frames(receipt);
        // Split inside an OSC frame, not at a frame boundary.
        let cut = frames.len() / 2;
        let cut = (cut..frames.len())
            .find(|&i| frames.is_char_boundary(i))
            .unwrap();
        processor.process_chunk(&frames[..cut], &silence, sid, &state);
        processor.process_chunk(&frames[cut..], &silence, sid, &state);
    }
    processor.process_chunk("\x1b]7770;state=awaiting\x1b\\", &silence, sid, &state);
    assert!(await_session(&state, sid, |s| s.awaiting_input).await);
    let card = snapshot(&state, sid)
        .question_card
        .expect("card from split receipt");
    assert_eq!(card.questions.len(), 2);
    assert_eq!(card.questions[1].header.as_deref(), Some("Sizes"));
}

// Catches a suggestion turning an explicitly busy native agent green.
#[test]
fn native_busy_is_not_completed_by_suggest_or_process_metadata() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-busy-suggest";
    agent_session(&state, sid, SHELL_IDLE);
    // Native frames are delivered by the terminal parser, as in a real PTY.
    install_test_grid(&state, sid, 24, 80, 1000);
    set_test_agent(&state, sid, "ego");
    let silence = test_session_silence(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, sid, &state);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .suggested_actions = Some(vec!["Next".into()]);
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("busy"));
    assert_eq!(snapshot.agent_state.as_deref(), Some("working"));
}

// Catches retained spinner output reopening a native completion.
#[test]
fn native_idle_is_not_reopened_by_working_screen() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-idle-spinner";
    agent_session(&state, sid, SHELL_IDLE);
    let silence = test_session_silence(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    apply_working_evidence(&state, &silence, sid, now_epoch_ms(), "working-screen");
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .shell_state
            .as_deref(),
        Some("idle")
    );
}

// Catches a native long-running task being timed out by a retained Ready screen.
#[test]
fn native_busy_is_not_closed_by_ready_or_silence() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-busy-ready";
    agent_session(&state, sid, SHELL_IDLE);
    let silence = test_session_silence(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    {
        let mut sl = silence.lock();
        let stale = std::time::Instant::now() - PROTOCOL_STALE_TIMEOUT;
        sl.evidence.busy.as_mut().unwrap().at = stale;
        sl.last_output_at = stale;
        sl.screen_ready_pending_since = Some(stale);
    }
    let decision = try_timer_idle_transition(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Ready,
        Some("claude"),
        Some(0),
    );
    assert!(!decision.transitioned);
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Unknown,
            Some("claude"),
            Some(0),
        )
        .transitioned,
        "native busy never uses completion-only stale-submission recovery"
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .shell_state
            .as_deref(),
        Some("busy")
    );
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", false);
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .shell_state
            .as_deref(),
        Some("busy")
    );
}

// Catches stale native authority leaking from an exited agent into its replacement.
#[test]
fn native_authority_retires_on_confirmed_foreground_exit() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-authority-exit";
    agent_session(&state, sid, SHELL_IDLE);
    let silence = test_session_silence(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_foreground_observed = true;
    apply_foreground_agent_observation(&state, sid, 1, None, true, false, "shell".into());
    assert!(silence.lock().native_state.activity().is_none());
    assert!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .is_none()
    );
}

// Catches a local native command inventing a model turn and stranding Enter's transport claim.
#[test]
fn native_idle_local_submit_releases_claim_without_inventing_work() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-local-submit";
    agent_session(&state, sid, SHELL_IDLE);
    let silence = test_session_silence(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    note_submitted_input(&state, sid);
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("idle")
    );
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(std::sync::atomic::Ordering::Acquire),
        SHELL_BUSY
    );
    silence.lock().screen_ready_pending_since =
        Some(std::time::Instant::now() - AGENT_READY_CONFIRM);
    let epoch = state
        .session_maps
        .session_states
        .get(sid)
        .unwrap()
        .turn_epoch;
    let decision = try_timer_idle_transition(
        &state,
        &silence,
        sid,
        AgentScreenActivity::Ready,
        Some("claude"),
        Some(epoch),
    );
    assert!(decision.transitioned);
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(std::sync::atomic::Ordering::Acquire),
        SHELL_IDLE
    );
    assert_eq!(silence.lock().native_state.activity(), Some(SHELL_IDLE));
}

// Catches legacy completion-only notifications disabling the only available busy adapter.
#[test]
fn completion_only_notify_keeps_working_adapter_available() {
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "completion-only-notify";
    agent_session(&state, sid, SHELL_BUSY);
    set_test_agent(&state, sid, "codex");
    let silence = test_session_silence(&state, sid);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    assert!(silence.lock().native_state.activity().is_none());
    apply_working_evidence(
        &state,
        &silence,
        sid,
        now_epoch_ms(),
        "working-screen-movement",
    );
    assert_eq!(
        state
            .session_state_with_shell(sid)
            .unwrap()
            .agent_state
            .as_deref(),
        Some("working")
    );
}

// Catches: a completed parent with a real ego-owned child still running is
// held busy, so queued mail and submits wait for the child (#3064-3141); or
// a managed ego session at that idle composer is reported or reprompted as
// stopped before its owned work settles (#3360-2a77).
#[cfg(unix)]
#[test]
fn recorded_ego_owned_work_keeps_composer_ready_but_defers_child_stop_report() {
    use base64::Engine;
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("ego-owned-child-2930.tcap"))
            .expect("recorded ego owned-child lifecycle");
    let (rows, cols) = capture.geometry.expect("recorded terminal geometry");
    let sid = "ego-owned-child-2930";
    let (state, silence) = chunk_trace_state(sid);
    let written = insert_recording_session(&state, sid);
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "coordinator".into());
    state.peer_agents.insert(
        sid.into(),
        crate::state::PeerAgent {
            tuic_session: sid.into(),
            mcp_session_id: "test".into(),
            name: "worker".into(),
            project: None,
            registered_at: 1,
        },
    );
    // Native tasks live in the agent process, outside the process-tree guard.
    let root = session_foreground_pid(&state, sid).expect("live foreground PTY");
    let quiet = vec![test_process_entry(root, 1, "ego", "/bin/ego", 3600)];
    let sweep = |now| crate::agent_health::report_stops(&state, now, &mut || Some(quiet.clone()));
    let reports = || {
        state.agent_inbox.get("coordinator").map_or(vec![], |mail| {
            mail.iter()
                .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                .filter(|m| m["type"] == "child_report")
                .collect()
        })
    };
    set_test_agent(&state, sid, "ego");
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .spawn_root_role = crate::state::SpawnRootRole::DirectProgram;
    install_test_grid(&state, sid, rows, cols, 2000);
    silence.lock().startup_settled = true;
    let mut events = state.event_bus.subscribe();
    let mut processor = ChunkProcessor::new(None, None);
    let mut utf8 = Utf8ReadBuffer::new();
    let mut escapes = EscapeAwareBuffer::new();
    let mut children = 0;
    let mut parent_completed = false;
    let mut working_after_parent = false;
    let mut collection_started = false;
    for (index, record) in capture.records.iter().enumerate() {
        if record.direction != crate::pty_capture::CaptureDirection::Output {
            continue;
        }
        let escaped = escapes.push(utf8.push(&record.data));
        let clean: &str = &escaped;
        processor.process_chunk(clean, &silence, sid, &state);
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
        // Read the recorded native lifecycle only as the phase oracle. Activity
        // under assertion comes from the production parser and accumulator above.
        for frame in clean.split("\x1b]7770;agent-event=").skip(1) {
            let encoded = frame.split('\x1b').next().unwrap();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .expect("complete recorded native frame");
            let frame: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            match frame["event"].as_str() {
                Some("child_start") => children += 1,
                // This recorded background result starts an automatic turn on
                // collection. Its journal proves settlement before that turn;
                // this producer path does not publish a rich child_end frame.
                Some("turn_start") if parent_completed && children > 0 => {
                    children = 0;
                    collection_started = true;
                }
                Some("turn_end") => parent_completed = true,
                _ => {}
            }
        }
        if parent_completed && children > 0 {
            let snapshot = state.session_state_with_shell(sid).unwrap();
            assert_eq!(
                snapshot.shell_state.as_deref(),
                Some("idle"),
                "record {index}: the parent turn ended, ego's composer takes input"
            );
            assert_eq!(
                snapshot.agent_state.as_deref(),
                Some("idle"),
                "record {index}: ready composer reports idle (#3185-fa22)"
            );
            assert!(
                snapshot.background_work,
                "record {index}: the owned child stays published for suspend safety"
            );
            assert!(
                should_inject_now(&state, sid),
                "record {index}: queued mail and submits must reach the idle composer"
            );
            if !working_after_parent {
                // The replay itself writes terminal protocol replies. Count
                // only new writes after the stop reporter runs.
                wait_for_injection_queue();
                let before = written.lock().unwrap().len();
                sweep(0);
                sweep(60_000);
                assert!(reports().is_empty(), "owned work is not a child stop");
                wait_for_injection_queue();
                assert_eq!(
                    written.lock().unwrap().len(),
                    before,
                    "no reprompt PTY input"
                );
            }
            working_after_parent = true;
        }
    }
    assert!(
        working_after_parent,
        "capture must contain a completed parent with a live child"
    );
    assert!(
        collection_started && children == 0,
        "recorded child result must be collected"
    );
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(snapshot.shell_state.as_deref(), Some("idle"));
    assert!(matches!(
        snapshot.agent_state.as_deref(),
        Some("idle" | "completed")
    ));
    assert!(!snapshot.background_work, "coarse idle clears owned work");
    sweep(120_000);
    sweep(134_999);
    assert!(
        reports().is_empty(),
        "wait a fresh 15 seconds after settlement"
    );
    sweep(135_000);
    sweep(135_001);
    let reports = reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["state"], "ended_without_result");
    assert_eq!(reports[0]["recovery"], "reprompt");
    wait_for_injection_queue();
}

// Catches: native busy blocking a requested Codex interrupt from returning idle.
#[test]
fn recorded_codex_interrupt_releases_native_busy() {
    let sid = "codex-interrupt-2961";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "codex");
    install_test_grid(&state, sid, 40, 132, 2000);
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    let capture =
        crate::pty_capture::decode_capture(&agent_prompt_fixture("codex-interrupt-2961.tcap"))
            .unwrap();
    let mut processor = ChunkProcessor::new(None, None);
    for record in capture.records {
        processor.process_chunk(
            std::str::from_utf8(&record.data).unwrap(),
            &silence,
            sid,
            &state,
        );
    }
    let activity = silence.lock().cached_screen_activity;
    assert_eq!(activity, AgentScreenActivity::Interrupted);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .background_probe_satisfied_turn_epoch = Some(0);
    // A historical banner alone cannot override native activity.
    assert!(
        !try_timer_idle_transition(&state, &silence, sid, activity, Some("codex"), Some(0))
            .transitioned
    );
    silence.lock().note_interrupt_requested();
    // Esc without a settled interrupt screen cannot release a running turn.
    assert!(
        !try_timer_idle_transition(
            &state,
            &silence,
            sid,
            AgentScreenActivity::Working,
            Some("codex"),
            Some(0)
        )
        .transitioned
    );
    try_timer_idle_transition(&state, &silence, sid, activity, Some("codex"), Some(0));
    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE
    );
    assert!(silence.lock().idle_confirmed());
    assert_eq!(silence.lock().native_state, NativeActivity::Idle);
    record_submitted_line(&state, sid, "resume".into(), 0);
    assert_eq!(
        state
            .session_maps
            .session_states
            .get(sid)
            .unwrap()
            .turn_epoch,
        1
    );
}

/// Catches: desktop input forcing CSI ?25h into the grid, so TUIC paints its
/// cursor bar where the CLI parked its hidden cursor (story 3179-2006).
#[cfg(all(unix, feature = "desktop"))]
#[tokio::test]
async fn desktop_input_keeps_the_child_hidden_cursor_hidden() {
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "hidden-cursor-desktop-input";
    insert_recording_session(&state, sid);
    state
        .grid
        .vt_log_buffers
        .insert(sid.into(), Mutex::new(hidden_cursor_grid()));

    write_pty_parts_off_thread(state.clone(), sid.into(), vec!["x".into()], None)
        .await
        .unwrap();
    let after_input = frame_cursor_visible(&state, sid);
    // The child still owns visibility: its own ?25h shows the cursor.
    state
        .grid
        .vt_log_buffers
        .get(sid)
        .unwrap()
        .lock()
        .process(b"\x1b[?25h");
    let after_child_show = frame_cursor_visible(&state, sid);
    close_pty_core(&state, sid, false);

    assert!(!after_input, "desktop input showed a cursor the child hid");
    assert!(after_child_show, "the child's ?25h must show the cursor");
}

/// Catches: the silence timer's inferred busy→idle forcing CSI ?25h into the
/// grid while the CLI keeps its cursor hidden (story 3179-2006).
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn inferred_idle_keeps_the_child_hidden_cursor_hidden() {
    tokio::time::pause();
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    let sid = "hidden-cursor-inferred-idle";
    agent_session(&state, sid, SHELL_BUSY);
    {
        let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
        session.agent_type = Some("codex".into());
        session.background_probe_satisfied_turn_epoch = Some(session.turn_epoch);
    }
    state
        .grid
        .vt_log_buffers
        .insert(sid.into(), Mutex::new(hidden_cursor_grid()));
    let silence = test_session_silence(&state, sid);
    {
        let mut silence = silence.lock();
        let settled = std::time::Instant::now() - std::time::Duration::from_secs(60);
        silence.last_output_at = settled;
        silence.last_chunk_at = settled;
        silence.screen_ready_pending_since = Some(settled);
        silence.cached_screen_activity = AgentScreenActivity::Ready;
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_silence_timer(silence, running.clone(), sid.into(), state.clone());
    tokio::task::yield_now().await;
    tokio::time::advance(SILENCE_CHECK_INTERVAL + std::time::Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    running.store(false, Ordering::Release);

    assert_eq!(
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire),
        SHELL_IDLE,
        "setup: the timer must infer the idle transition"
    );
    assert!(
        !frame_cursor_visible(&state, sid),
        "inferred idle showed a cursor the child hid"
    );
}

// Catches: deferred steering treats a still-running Stop hook as completed.
#[test]
fn recorded_claude_deferred_steer_keeps_shell_busy() {
    let trace = trace_capture_through_process_chunk(
        &agent_prompt_fixture("claude-stop-hook-steer-old-2869.tcap"),
        Some("claude"),
    );
    assert_eq!(trace.shell_state, Some(SHELL_BUSY));
}

// Catches: forced steering loses busy state after the next real client request.
#[test]
fn recorded_claude_forced_steer_keeps_shell_busy() {
    let trace = trace_capture_through_process_chunk(
        &agent_prompt_fixture("claude-stop-hook-steer-forced-2869.tcap"),
        Some("claude"),
    );
    assert_eq!(trace.shell_state, Some(SHELL_BUSY));
}

// Catches: ignoring Stop keeps a completed turn busy even if its golden is regenerated.
#[tokio::test]
async fn grok_stop_hook_releases_busy_without_a_replay_golden() {
    let sid = "independent-stop-hook";
    let (state, mut processor) = grok_hook_state(sid);
    let events = recorded_grok_hooks("allow");
    let (stop, before_stop) = events.split_last().expect("recorded completion");
    assert_eq!(stop["hookEventName"], "stop");
    for event in before_stop {
        feed_grok_hook(&state, &mut processor, sid, event);
    }
    let shell = || {
        state
            .session_maps
            .shell_states
            .get(sid)
            .unwrap()
            .load(Ordering::Acquire)
    };
    // Omitting Stop is the mutation: a self-generated snapshot still compares
    // equal to itself, but it does not satisfy the literal completion contract.
    assert_eq!(shell(), SHELL_BUSY);
    feed_grok_hook(&state, &mut processor, sid, stop);
    assert_eq!(shell(), SHELL_IDLE);
    assert!(await_session(&state, sid, |session| !session.awaiting_input).await);
}

/// Catches: native compaction is idle, emits premature parent mail, or a stale
/// compaction end closes the next ordinary turn. The screen bytes are retained
/// real output; additive lifecycle frames below specify the producer contract.
#[test]
fn ego_native_compaction_lifecycle_keeps_working_until_settlement() {
    use base64::Engine;
    for next_boundary in ["compaction_end", "turn_start", "turn_end"] {
        let sid = format!("ego-compaction-{next_boundary}");
        let (state, silence) = chunk_trace_state(&sid);
        set_test_agent(&state, &sid, "ego");
        install_test_grid(&state, &sid, 63, 160, 2000);
        state
            .session_maps
            .session_parent
            .insert(sid.clone(), "parent".into());
        state.agent_inbox.entry("parent".into()).or_default();
        let mut processor = ChunkProcessor::new(None, None);
        let native_session = "af85bdd3-9138-57d0-bf70-ca777654e207";
        let frame = |event: &str, turn: Option<&str>| {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version": 1, "agent": "ego", "session": native_session,
                "turn": turn, "event": event, "id": null, "data": {}
            }))
            .unwrap();
            format!(
                "\x1b]7770;agent-event={}\x1b\\",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        };
        let snapshot = || state.session_state_with_shell(&sid).unwrap().agent_state;
        let idle_mails = || {
            state
                .agent_inbox
                .get("parent")
                .unwrap()
                .iter()
                .filter(|mail| {
                    serde_json::from_str::<serde_json::Value>(&mail.content).is_ok_and(|value| {
                        value["type"] == "state_change" && value["state"] == "idle"
                    })
                })
                .count()
        };
        processor.process_chunk(&frame("session_start", None), &silence, &sid, &state);
        processor.process_chunk(
            &frame("turn_start", Some("previous-turn")),
            &silence,
            &sid,
            &state,
        );
        processor.process_chunk("\x1b]7770;state=idle\x07", &silence, &sid, &state);
        processor.process_chunk(
            &frame("turn_end", Some("previous-turn")),
            &silence,
            &sid,
            &state,
        );
        state.agent_inbox.get_mut("parent").unwrap().clear();
        assert_eq!(
            snapshot().as_deref(),
            Some("idle"),
            "fixture begins after a settled turn"
        );
        processor.process_chunk(&frame("compaction_start", None), &silence, &sid, &state);
        assert_eq!(
            snapshot().as_deref(),
            Some("working"),
            "native compaction must open busy"
        );
        let (_, screen) =
            include_str!("../../fixtures/agent_prompts/ego-compaction-entry-3434.pty")
                .split_once("\x1b\\")
                .unwrap();
        processor.process_chunk(screen, &silence, &sid, &state);
        // Coarse idle is background metadata while the native compaction owns activity.
        processor.process_chunk("\x1b]7770;state=idle\x07", &silence, &sid, &state);
        assert_eq!(snapshot().as_deref(), Some("working"));
        assert_eq!(
            idle_mails(),
            0,
            "no stopped mail while compaction owns activity"
        );
        processor.process_chunk(
            &frame(
                next_boundary,
                (next_boundary != "compaction_end").then_some("next-turn"),
            ),
            &silence,
            &sid,
            &state,
        );
        if next_boundary == "turn_start" {
            processor.process_chunk(&frame("compaction_end", None), &silence, &sid, &state);
            processor.process_chunk(
                "\x1b[61;1H\x1b[J◓ Working 0s · Esc to interrupt\r\n> ",
                &silence,
                &sid,
                &state,
            );
            assert_eq!(
                snapshot().as_deref(),
                Some("working"),
                "stale compaction end must not close ordinary work"
            );
            processor.process_chunk("\x1b]7770;state=idle\x07", &silence, &sid, &state);
            processor.process_chunk(
                &frame("turn_end", Some("next-turn")),
                &silence,
                &sid,
                &state,
            );
        }
        // A ready composer may retain old compaction text in the content above it.
        processor.process_chunk("\x1b[60;1H◓ Compacting 7m 17s · Esc to interrupt\x1b[61;1H\x1b[J▰▰▱▱▱▱▱▱▱▱ trust=yolo\r\n> ", &silence, &sid, &state);
        processor.process_chunk(&frame("compaction_end", None), &silence, &sid, &state);
        assert_eq!(snapshot().as_deref(), Some("idle"));
        assert_eq!(idle_mails(), 1, "settlement must report idle exactly once");
    }
}

/// Catches: the checkpoint model turn that ego runs inside its compaction scope
/// (ego-core `prepare_compaction` publishes `TurnStarted`/`TurnCompleted`, and
/// the printer writes coarse idle at that `TurnCompleted`) retires the
/// compaction hold, so the parent gets idle mail before `compaction_end`
/// while ego still activates the successor session.
#[test]
fn ego_compaction_checkpoint_turn_does_not_end_the_compaction_hold() {
    use base64::Engine;
    let sid = "ego-compaction-checkpoint-turn";
    let (state, silence) = chunk_trace_state(sid);
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, 63, 160, 2000);
    state
        .session_maps
        .session_parent
        .insert(sid.to_string(), "parent".into());
    state.agent_inbox.entry("parent".into()).or_default();
    let mut processor = ChunkProcessor::new(None, None);
    let frame = |event: &str, turn: Option<&str>| {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1, "agent": "ego", "session": "af85bdd3-9138-57d0-bf70-ca777654e207",
            "turn": turn, "event": event, "id": null, "data": {}
        }))
        .unwrap();
        format!(
            "\x1b]7770;agent-event={}\x1b\\",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    };
    let snapshot = || state.session_state_with_shell(sid).unwrap().agent_state;
    let idle_mails = || {
        state
            .agent_inbox
            .get("parent")
            .unwrap()
            .iter()
            .filter(|mail| {
                serde_json::from_str::<serde_json::Value>(&mail.content)
                    .is_ok_and(|value| value["type"] == "state_change" && value["state"] == "idle")
            })
            .count()
    };
    processor.process_chunk(&frame("session_start", None), &silence, sid, &state);
    processor.process_chunk(
        &frame("turn_start", Some("user-turn")),
        &silence,
        sid,
        &state,
    );
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, sid, &state);
    // A context-limit turn: ego withholds its coarse idle (1342-190c).
    processor.process_chunk(&frame("turn_end", Some("user-turn")), &silence, sid, &state);
    state.agent_inbox.get_mut("parent").unwrap().clear();
    processor.process_chunk(&frame("compaction_start", None), &silence, sid, &state);
    // The checkpoint turn inside the compaction scope, in producer wire order:
    // coarse busy before turn_start, coarse idle before turn_end.
    processor.process_chunk("\x1b]7770;state=busy\x07", &silence, sid, &state);
    processor.process_chunk(
        &frame("turn_start", Some("checkpoint")),
        &silence,
        sid,
        &state,
    );
    processor.process_chunk("\x1b]7770;state=idle\x07", &silence, sid, &state);
    processor.process_chunk(
        &frame("turn_end", Some("checkpoint")),
        &silence,
        sid,
        &state,
    );
    assert_eq!(
        snapshot().as_deref(),
        Some("working"),
        "successor activation is still inside the compaction scope"
    );
    assert_eq!(idle_mails(), 0, "idle mail before compaction_end");
    processor.process_chunk(&frame("compaction_end", None), &silence, sid, &state);
    assert_eq!(snapshot().as_deref(), Some("idle"));
    assert_eq!(idle_mails(), 1, "compaction end reports idle once");
}

/// Catches: a native failed turn becomes idle behind its owned background work,
/// so the existing child-report channel never tells its parent about the refusal.
#[cfg(unix)]
#[test]
fn ego_refused_turn_with_background_work_reports_once() {
    let sid = "ego-refused-background";
    let (state, silence) = chunk_trace_state(sid);
    let written = insert_recording_session(&state, sid);
    state
        .session_maps
        .session_parent
        .insert(sid.into(), "coordinator".into());
    state.peer_agents.insert(
        sid.into(),
        crate::state::PeerAgent {
            tuic_session: sid.into(),
            mcp_session_id: "test".into(),
            name: "worker".into(),
            project: None,
            registered_at: 1,
        },
    );
    set_test_agent(&state, sid, "ego");
    install_test_grid(&state, sid, 41, 128, 2000);
    silence.lock().startup_settled = true;
    let mut processor = ChunkProcessor::new(None, None);
    let mut events = state.event_bus.subscribe();
    // Derived from the captured final screen; the companion fixture note lists
    // constructed protocol frames and the limits of this evidence.
    let fixture = std::str::from_utf8(include_bytes!(
        "../../fixtures/agent_prompts/ego-refused-background-3701.pty"
    ))
    .unwrap();
    for read in ego_reads(fixture, None) {
        processor.process_chunk(&read, &silence, sid, &state);
        while let Ok(event) = events.try_recv() {
            crate::state::tests_support::apply_replay_event(&state, &event);
        }
    }
    let snapshot = state.session_state_with_shell(sid).unwrap();
    assert_eq!(
        (snapshot.agent_state.as_deref(), snapshot.background_work),
        (Some("error"), true)
    );
    let reason = snapshot.last_error.unwrap();
    assert_eq!(
        reason,
        "Invalid prompt: your prompt was flagged as potentially violating our usage policy. Please try again with a different prompt: https://platform.openai.com/docs/guides/reasoning#advice-on-prompting"
    );
    for now in [0, 60_000, 120_000] {
        crate::agent_health::report_stops(&state, now, &mut || Some(vec![]));
        wait_for_injection_queue();
    }
    let reports: Vec<serde_json::Value> =
        state.agent_inbox.get("coordinator").map_or(vec![], |mail| {
            mail.iter()
                .filter_map(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok())
                .filter(|m| m["type"] == "child_report")
                .collect()
        });
    assert_eq!(
        reports
            .iter()
            .map(|r| (
                r["state"].clone(),
                r["recovery"].clone(),
                r["detail"]["reason"].clone()
            ))
            .collect::<Vec<_>>(),
        vec![(
            serde_json::json!("error"),
            serde_json::json!("retry"),
            serde_json::json!(reason)
        )]
    );
    assert_eq!(
        String::from_utf8_lossy(&written.lock().unwrap())
            .matches("continue")
            .count(),
        1
    );
}
