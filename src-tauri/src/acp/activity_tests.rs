//! Activity derived from standard v2 updates, frame by frame.
//!
//! The frames are the JSON shapes the v2 schema defines (`state_update`,
//! `subagent_update`, `tool_call_update`), parsed through the same
//! `SessionUpdate` type the connection actor receives.

use crate::acp::schema as acp;
use serde_json::{Value, json};

use super::*;

fn update(frame: Value) -> acp::SessionUpdate {
    serde_json::from_value(frame).expect("the frame is a v2 session update")
}

fn state(state: &str) -> acp::SessionUpdate {
    update(json!({ "sessionUpdate": "state_update", "state": state, "background": [] }))
}

fn subagent(
    session_id: &str,
    frame_state: Option<&str>,
    title: Option<&str>,
) -> acp::SessionUpdate {
    let mut frame = json!({ "sessionUpdate": "subagent_update", "sessionId": session_id });
    if let Some(frame_state) = frame_state {
        frame["state"] = json!({ "state": frame_state, "background": [] });
    }
    if let Some(title) = title {
        frame["title"] = json!(title);
    }
    update(frame)
}

fn tool(id: &str, title: Option<&str>, status: Option<&str>) -> acp::SessionUpdate {
    let mut frame = json!({ "sessionUpdate": "tool_call_update", "toolCallId": id });
    if let Some(title) = title {
        frame["title"] = json!(title);
    }
    if let Some(status) = status {
        frame["status"] = json!(status);
    }
    update(frame)
}

#[derive(Default)]
struct Session {
    tracker: ActivityTracker,
    running: bool,
    activity: AcpChatActivity,
}

impl Session {
    fn see(&mut self, update: &acp::SessionUpdate) -> &AcpChatActivity {
        self.tracker.observe(update, self.running);
        self.activity = self
            .tracker
            .derive(self.running, Vec::new(), &self.activity);
        &self.activity
    }
}

#[test]
fn a_running_subagent_keeps_the_chat_busy_until_it_reports_idle() {
    // RED: subagent_update drives the activity indicator — catches: childActivity still read.
    let mut session = Session::default();
    let activity = session.see(&subagent("child-1", Some("running"), Some("Review")));
    assert_eq!(activity.state, AcpChatActivityState::Busy);
    assert_eq!(
        activity.children,
        vec![AcpChildActivity {
            session_id: "child-1".into(),
            title: Some("Review".into()),
        }]
    );

    let activity = session.see(&subagent("child-1", Some("idle"), None));
    assert_eq!(activity.state, AcpChatActivityState::Idle);
    assert_eq!(activity.children, [] as [AcpChildActivity; 0]);
}

#[test]
fn a_subagent_with_an_unknown_state_counts_as_working() {
    let mut session = Session::default();
    let activity = session.see(&subagent("child-1", Some("unknown"), None));
    assert_eq!(activity.state, AcpChatActivityState::Busy);
}

#[test]
fn a_subagent_title_patch_does_not_restart_or_duplicate_the_entry() {
    let mut session = Session::default();
    session.see(&subagent("child-1", Some("running"), Some("Review")));
    let activity = session.see(&subagent("child-1", None, Some("Review the diff")));
    assert_eq!(activity.children.len(), 1);
    assert_eq!(
        activity.children[0].title.as_deref(),
        Some("Review the diff")
    );
}

#[test]
fn an_idle_report_for_a_subagent_never_seen_adds_nothing() {
    let mut session = Session::default();
    let activity = session.see(&subagent("child-9", Some("idle"), None));
    assert_eq!(activity.children, [] as [AcpChildActivity; 0]);
    assert_eq!(activity.state, AcpChatActivityState::Idle);
}

// catches: a display-only patch for an unseen child, or a cleared (`null`)
// state, latching a child as working so the chat never returns to idle.
#[test]
fn a_subagent_without_a_working_state_is_not_activity() {
    let mut session = Session::default();
    let activity = session.see(&subagent("child-1", None, Some("Reviewer")));
    assert!(
        activity.children.is_empty(),
        "an omitted state adds no child"
    );

    session.see(&subagent("child-1", Some("running"), None));
    let activity = session.see(&update(
        json!({ "sessionUpdate": "subagent_update", "sessionId": "child-1", "state": null }),
    ));
    assert!(activity.children.is_empty(), "a null state ends the child");
    assert_eq!(activity.state, AcpChatActivityState::Idle);
}

#[test]
fn the_agent_state_decides_busy_waiting_and_idle() {
    let mut session = Session::default();
    assert_eq!(
        session.see(&state("running")).state,
        AcpChatActivityState::Busy
    );
    assert_eq!(
        session.see(&state("requires_action")).state,
        AcpChatActivityState::Awaiting
    );
    // An unknown state is busy, never idle.
    assert_eq!(
        session.see(&state("unknown")).state,
        AcpChatActivityState::Busy
    );
    assert_eq!(
        session.see(&state("idle")).state,
        AcpChatActivityState::Idle
    );
}

#[test]
fn a_tool_call_update_opens_and_closes_a_live_tool() {
    let mut session = Session {
        running: true,
        ..Session::default()
    };
    let activity = session.see(&tool("t1", Some("Read file"), Some("in_progress")));
    assert_eq!(
        activity.tools,
        vec![AcpActiveTool {
            tool_call_id: "t1".into(),
            title: "Read file".into()
        }]
    );
    // A patch that names no status leaves the call open.
    let activity = session.see(&tool("t1", Some("Read src/lib.rs"), None));
    assert_eq!(activity.tools[0].title, "Read src/lib.rs");
    let activity = session.see(&tool("t1", None, Some("completed")));
    assert_eq!(activity.tools, [] as [AcpActiveTool; 0]);
}

#[test]
fn a_turn_end_clears_tools_and_records_an_interruption() {
    let mut session = Session {
        running: true,
        ..Session::default()
    };
    session.see(&tool("t1", Some("Run"), Some("in_progress")));
    session.running = false;
    session.tracker.turn_ended(true);
    let activity = session.tracker.derive(false, Vec::new(), &session.activity);
    assert_eq!(activity.tools, [] as [AcpActiveTool; 0]);
    assert!(activity.interrupted);
}
