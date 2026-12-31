use super::*;
use crate::acp::{AcpAgentDefinition, EgoAcpConfig};
use crate::acp_chat::{ChatAgent, ChatLaunch};
use std::path::PathBuf;

// Contract: literal argv and env survive save/reopen, adapter launches get no
// ego flags, old saves remain ego, and relative paths/NUL argv are refused.
#[test]
fn generic_launch_boundary() {
    let root = if cfg!(windows) {
        PathBuf::from("C:/workspace")
    } else {
        PathBuf::from("/workspace")
    };
    for (agent, binary) in [
        (ChatAgent::Codex, "codex-acp"),
        (ChatAgent::Claude, "claude-agent-acp"),
    ] {
        let launch = ChatLaunch {
            agent,
            executable: root.join(binary).to_string_lossy().into_owned(),
            args: vec!["literal space".into(), "--literal".into()],
            env: std::collections::BTreeMap::from([(
                "ACP_PROBE".into(),
                "value with spaces".into(),
            )]),
            profile: String::new(),
            master_prompt: String::new(),
            workspace: root.clone(),
            peer_id: "peer".into(),
        };
        let saved = serde_json::to_value(&launch).unwrap();
        assert_eq!(
            saved["args"],
            serde_json::json!(["literal space", "--literal"])
        );
        assert_eq!(
            saved["env"],
            serde_json::json!({"ACP_PROBE": "value with spaces"})
        );
        assert_eq!(
            saved["agent"],
            if agent == ChatAgent::Codex {
                "codex"
            } else {
                "claude"
            }
        );
        let reopened: ChatLaunch = serde_json::from_value(saved).unwrap();
        let definition = AcpAgentDefinition {
            executable: reopened.executable.into(),
            args: reopened.args,
            env: reopened.env,
        };
        let spec = crate::acp::AcpLaunch::Agent(&definition)
            .spec(&root)
            .unwrap();
        assert_eq!(spec.program, root.join(binary));
        assert_eq!(spec.args, ["literal space", "--literal"]);
        let mut invalid = definition.clone();
        invalid.executable = PathBuf::from("relative");
        assert_eq!(
            crate::acp::AcpLaunch::Agent(&invalid)
                .spec(&root)
                .unwrap_err()
                .code,
            crate::acp::AcpClientErrorCode::InvalidInput
        );
        invalid = definition.clone();
        invalid.args = vec!["bad\0argument".into()];
        assert_eq!(
            crate::acp::AcpLaunch::Agent(&invalid)
                .spec(&root)
                .unwrap_err()
                .code,
            crate::acp::AcpClientErrorCode::InvalidInput
        );
    }
    let old: ChatLaunch = serde_json::from_value(serde_json::json!({
        "executable": root.join("ego"), "profile": "wide", "workspace": root, "peerId": "peer"
    }))
    .unwrap();
    assert_eq!(old.agent, ChatAgent::Ego);
    assert_eq!(
        crate::acp::launch_spec(
            &EgoAcpConfig {
                ai_chat: false,
                executable: old.executable.into(),
                profile: old.profile,
                master_prompt: old.master_prompt
            },
            &root
        )
        .unwrap()
        .args,
        ["acp", "-C", root.to_str().unwrap(), "--profile", "wide"]
    );
    // Setup notifications may arrive before the session/new response. Keep only
    // the notices claimed by its exact id, and do not admit unrelated output.
    let init = serde_json::from_str(include_str!(
        "../../../tests/fixtures/acp/ego-0.4.23-v2-initialize.json"
    ))
    .unwrap();
    let connection_id = AcpConnectionId::new();
    let journal = Arc::new(AcpEventJournal::new(
        connection_id,
        1,
        tokio::sync::broadcast::channel(16).0,
    ));
    let mut actor = ConnectionActor::new(
        connection_id,
        Arc::new(crate::acp::capability_snapshot(&init).unwrap()),
        journal.clone(),
        Arc::new(|_| {}),
    );
    actor.unidentified_attaches = 1;
    for id in ["ours", "unrelated"] {
        actor.project(serde_json::from_value(serde_json::json!({
            "sessionId": id, "update": {"sessionUpdate": "notice", "severity": "warning", "title": "MCP excluded by adapter policy"}
        })).unwrap());
    }
    assert_eq!(journal.page(1, None, None).unwrap().events.len(), 0);
    actor.record(
        Attached {
            session_id: "ours".into(),
            config_options: None,
            available_commands: Vec::new(),
            profile_warnings: vec![],
            forked: false,
            config_pending: false,
        },
        AcpSessionAuthority {
            cwd: root.clone(),
            additional_directories: vec![],
            mcp_servers: vec![],
        },
        Attaching::default(),
    );
    let notices: Vec<_> = journal
        .page(1, None, None)
        .unwrap()
        .events
        .into_iter()
        .filter_map(|event| match event.event {
            AcpClientEvent::SessionUpdate { update } => Some(serde_json::to_value(update).unwrap()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        [
            serde_json::json!({"sessionUpdate": "notice", "severity": "warning", "title": "MCP excluded by adapter policy"})
        ]
    );
}
