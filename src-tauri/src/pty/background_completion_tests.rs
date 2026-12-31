//! Recorded native stop frames, the real queue gate and observable PTY bytes.
//! Frames were extracted without modification from terminal ecffe3ff on
//! 2026-11-12 (native session 01a1cdaf-5e76-76cf-8758-e0ce876f27e4).
#![cfg(unix)]

use super::*;

#[test]
fn native_stop_revokes_prequeued_and_late_completions_but_preserves_explicit_input() {
    // Catches: arrival-only suppression, a later turn rearming old work,
    // text-prefix suppression of user input, and retry duplication.
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "native-background-stop";
    crate::test_support::agent_session(&state, sid, SHELL_BUSY);
    state
        .session_maps
        .session_states
        .get_mut(sid)
        .unwrap()
        .agent_type = Some("ego".into());
    let bytes = crate::test_support::insert_recording_session(&state, sid);
    let mut processor = ChunkProcessor::new(None, None);
    let mut frames = include_str!("../fixtures/agent_prompts/ego-user-stop.frames").lines();
    processor.receive_ego_background_event(&state, sid, frames.next().unwrap());
    let old_origin = state
        .session_maps
        .session_states
        .get(sid)
        .unwrap()
        .background_wake_origin
        .0
        .clone();
    enqueue_automatic_completion(
        &state,
        sid,
        "OLD-AUTOMATIC-RESULT",
        Some("old-job"),
        &old_origin,
    )
    .unwrap();
    enqueue_user_command(&state, sid, "BG DONE is my explicit request", None).unwrap();
    assert_eq!(list_queued_commands(&state, sid).len(), 2);
    assert!(bytes.lock().unwrap().is_empty());
    for frame in frames {
        processor.receive_ego_background_event(&state, sid, frame);
    }
    assert_eq!(processor.ego_events.outcome(), Some("interrupted"));
    let new_origin = state
        .session_maps
        .session_states
        .get(sid)
        .unwrap()
        .background_wake_origin
        .0
        .clone();
    assert_ne!(new_origin, old_origin);
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
    flush_pending_injections_blocking(&state, sid);
    let delivered = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(
        delivered.contains("BG DONE is my explicit request"),
        "{delivered:?}"
    );
    assert!(!delivered.contains("OLD-AUTOMATIC-RESULT"), "{delivered:?}");
    assert!(list_queued_commands(&state, sid).is_empty());

    // The explicit request has now completed; old work still has no authority.
    transition_explicit_shell_state(&state, sid, SHELL_IDLE, "idle", true);
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
    let before = bytes.lock().unwrap().clone();
    for _ in 0..2 {
        let receipt = enqueue_automatic_completion(
            &state,
            sid,
            "LATE-OLD-RESULT",
            Some("late-job"),
            &old_origin,
        )
        .unwrap();
        assert!(receipt.accepted && receipt.retained && !receipt.typed);
    }
    assert_eq!(*bytes.lock().unwrap(), before);
    assert!(list_queued_commands(&state, sid).is_empty());

    // Freshly admitted work remains eligible and retains keyed retry identity.
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    for _ in 0..2 {
        let receipt = enqueue_automatic_completion(
            &state,
            sid,
            "NEW-AUTOMATIC-RESULT",
            Some("new-job"),
            &new_origin,
        )
        .unwrap();
        assert!(!receipt.retained);
    }
    assert_eq!(list_queued_commands(&state, sid).len(), 1);
}

/// `amp` confirms a submission by the write alone, so the queue drains without a screen.
fn busy_agent_with_completion_origin(state: &AppState, sid: &str) {
    crate::test_support::agent_session(state, sid, SHELL_BUSY);
    let mut session = state.session_maps.session_states.get_mut(sid).unwrap();
    session.agent_type = Some("amp".into());
    session.background_wake_origin = crate::state::BackgroundWakeOrigin("origin".into());
}

fn queue_completion(state: &AppState, sid: &str, text: &str) {
    enqueue_automatic_completion(state, sid, text, None, "origin").unwrap();
}

/// End the turn, let the queue deliver once, and return what reached the terminal.
fn typed_in_next_idle_window(
    state: &AppState,
    sid: &str,
    bytes: &std::sync::Mutex<Vec<u8>>,
) -> String {
    transition_explicit_shell_state(state, sid, SHELL_IDLE, "idle", true);
    state
        .session_maps
        .silence_states
        .get(sid)
        .unwrap()
        .lock()
        .confirm_idle();
    flush_pending_injections_blocking(state, sid);
    String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap()
}

#[test]
fn waiting_completions_arrive_in_one_text_and_commands_keep_their_order() {
    // Catches: one model turn for each finished job, and a user command that is
    // joined, dropped or reordered because its text looks like a completion.
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "joined-completions";
    busy_agent_with_completion_origin(&state, sid);
    let bytes = crate::test_support::insert_recording_session(&state, sid);
    queue_completion(&state, sid, "BG DONE exit=0 log=/a.log cmd=build");
    enqueue_user_command(&state, sid, "BG DONE exit=9 is my own text", None).unwrap();
    queue_completion(&state, sid, "BG DONE exit=7 log=/b.log cmd=test");
    enqueue_user_command(&state, sid, "second", None).unwrap();
    queue_completion(&state, sid, "BG DONE exit=124 log=/c.log cmd=lint");

    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15\x1b[200~BG DONE exit=0 log=/a.log cmd=build\n\
         BG DONE exit=7 log=/b.log cmd=test\n\
         BG DONE exit=124 log=/c.log cmd=lint\x1b[201~\r"
    );
    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15BG DONE exit=9 is my own text\r"
    );
    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15second\r"
    );

    // A command at the head goes alone; one completion alone keeps its plain text.
    transition_explicit_shell_state(&state, sid, SHELL_BUSY, "busy", true);
    enqueue_user_command(&state, sid, "third", None).unwrap();
    queue_completion(&state, sid, "BG DONE exit=0 log=/d.log cmd=fmt");
    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15third\r"
    );
    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15BG DONE exit=0 log=/d.log cmd=fmt\r"
    );
    assert!(list_queued_commands(&state, sid).is_empty());
}

#[test]
fn joined_completions_return_to_the_queue_when_nothing_was_written() {
    // Catches: a failed write that restores only the first of the joined completions.
    let state = crate::state::tests_support::make_test_app_state();
    let sid = "joined-completions-retry";
    busy_agent_with_completion_origin(&state, sid);
    let bytes = crate::test_support::insert_recording_session(&state, sid);
    queue_completion(&state, sid, "job one");
    enqueue_user_command(&state, sid, "command", None).unwrap();
    queue_completion(&state, sid, "job two");
    let (_, session) = state.session_maps.sessions.remove(sid).unwrap();

    assert_eq!(typed_in_next_idle_window(&state, sid, &bytes), "");
    let waiting: Vec<_> = list_queued_commands(&state, sid)
        .into_iter()
        .map(|entry| entry.text)
        .collect();
    assert_eq!(waiting, ["job one", "job two", "command"]);

    state.session_maps.sessions.insert(sid.into(), session);
    assert_eq!(
        typed_in_next_idle_window(&state, sid, &bytes),
        "\x15\x1b[200~job one\njob two\x1b[201~\r"
    );
}
