//! Story092 batch 1: final ACP launch, initialize, and capability contract.
//!
//! These tests intentionally name the crate-visible ACP boundary that the
//! implementation must provide.  They do not exercise later session or turn
//! lifecycle behavior.

use agent_client_protocol::schema::ProtocolVersion;
use serde_json::json;
use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpClientErrorCode, AcpConnectRequest, AcpOperation, AcpReconnectRequest, AcpUnavailableReason,
    EgoAcpConfig, build_initialize_request, capability_snapshot, launch_spec,
};

use crate::acp_support;

#[test]
fn configured_ego_launch_is_direct_and_has_exact_argv() {
    let executable = acp_support::absolute("/opt/ego/bin/ego");
    let root = acp_support::absolute("/private/tmp/worktree");
    let spec = launch_spec(
        &EgoAcpConfig {
            executable: executable.clone(),
            profile: String::new(),
            master_prompt: String::new(),
            ai_chat: false,
        },
        &root,
    )
    .unwrap();

    assert_eq!(spec.program, executable);
    assert_eq!(
        spec.args,
        ["acp", "-C", root.to_str().expect("a UTF-8 root")]
    );
}

#[test]
fn selected_user_profile_is_one_launch_argument() {
    let root = acp_support::absolute("/private/tmp/worktree");
    let spec = launch_spec(
        &EgoAcpConfig {
            executable: acp_support::absolute("/opt/ego/bin/ego"),
            profile: "coordinator".to_string(),
            master_prompt: String::new(),
            ai_chat: false,
        },
        &root,
    )
    .unwrap();

    assert_eq!(
        spec.args,
        [
            "acp",
            "-C",
            root.to_str().unwrap(),
            "--profile",
            "coordinator"
        ]
    );
}

#[test]
fn ambiguous_profile_names_are_refused_before_launch() {
    for profile in [
        "-other",
        "my profile",
        " profile",
        "profile\nother",
        "name\u{a0}part",
    ] {
        let error = launch_spec(
            &EgoAcpConfig {
                executable: acp_support::absolute("/opt/ego/bin/ego"),
                profile: profile.to_string(),
                master_prompt: String::new(),
                ai_chat: false,
            },
            &acp_support::absolute("/private/tmp/worktree"),
        )
        .expect_err("ambiguous profile must not reach ego");
        assert!(error.message.contains("profile"), "{error:?}");
    }
    let too_long = "a".repeat(65);
    assert!(
        launch_spec(
            &EgoAcpConfig {
                executable: acp_support::absolute("/opt/ego/bin/ego"),
                profile: too_long,
                master_prompt: String::new(),
                ai_chat: false,
            },
            &acp_support::absolute("/private/tmp/worktree"),
        )
        .is_err()
    );
}

#[tokio::test]
async fn selected_profile_reaches_the_process_and_session_new_carries_no_host_policy() {
    let fixture = acp_support::Fixture::with("session-new");
    let root = fixture.root();
    std::fs::write(root.join("expected-profile.txt"), "coordinator").unwrap();
    let mut config = acp_support::Fixture::config();
    config.profile = "coordinator".to_string();

    let connection = fixture
        .manager
        .connect(
            &config,
            AcpConnectRequest {
                root: root.clone(),
                env: None,
            },
        )
        .await
        .expect("ego received the selected profile");
    fixture
        .manager
        .new_session(connection.connection_id, acp_support::authority(root))
        .await
        .expect("session/new carries no host policy");
    fixture
        .manager
        .list_sessions(connection.connection_id, Default::default())
        .await
        .expect("complete the fixture scenario");
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn invalid_profile_on_reconnect_preserves_the_current_connection() {
    let fixture = acp_support::Fixture::with("ready");
    let connection = fixture.connect().await;
    let mut config = acp_support::Fixture::config();
    config.profile = "-invalid".to_string();

    let error = fixture
        .manager
        .reconnect(
            &config,
            AcpReconnectRequest {
                connection_id: connection.connection_id,
                root: fixture.root(),
            },
        )
        .await
        .expect_err("an invalid profile cannot replace the live ego process");
    assert_eq!(error.code, AcpClientErrorCode::InvalidInput);
    assert_eq!(
        fixture.manager.snapshot(connection.connection_id).unwrap(),
        connection
    );
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

// RED: initialize requests V2 with info — catches: client still pinned to V1.
#[test]
fn initialize_is_v2_with_info_and_advertises_exact_client_capabilities() {
    let request = build_initialize_request();
    assert_eq!(request.protocol_version, ProtocolVersion::V2);
    assert_eq!(request.info.name, "tuicommander");
    assert_eq!(request.info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        serde_json::to_value(&request.capabilities).unwrap(),
        json!({
            // Advertised because this client seats an `elicitation/create` and
            // lets a person answer it. Ego reads exactly this key and settles
            // its questions `Unavailable` without it, so the claim here and the
            // seat in the actor have to be made and unmade together.
            "elicitation": {"form": {}},
            // Card replay (plan acp-v2-client Step 3) and the unstable
            // session/fork (ego 1220), one flat key each under ego's namespace.
            // Child activity and compaction are standard v2 updates, so they
            // need no opt-in.
            "_meta": {
                "it.straus.ego/cardReplay": {"version": 1},
                "it.straus.ego/sessionFork": {}
            }
        })
    );
}

/// The bytes ego actually sends, not the shape this plan predicted it would.
///
/// The answer is the one recorded from ego 0.4.23 over v2
/// (`tests/fixtures/acp/ego-0.4.23-v2-initialize.json`). The ego extensions
/// hang off `capabilities._meta`, and pause and resume arrive as one `hold`
/// entry carrying both method names under one version: two halves of one
/// extension, which two independent versions could make disagree.
fn ego_initialize_response() -> serde_json::Value {
    let recorded = std::fs::read_to_string("tests/fixtures/acp/ego-0.4.23-v2-initialize.json")
        .expect("the recorded ego initialize answer");
    serde_json::from_str(&recorded).expect("recorded JSON")
}

/// The recorded answer with its ego extensions replaced.
fn with_extensions(extensions: serde_json::Value) -> acp::InitializeResponse {
    let mut response = ego_initialize_response();
    response["capabilities"]["_meta"] = extensions;
    serde_json::from_value(response).unwrap()
}

#[test]
fn initialize_response_becomes_an_immutable_full_capability_snapshot() {
    let response: acp::InitializeResponse =
        serde_json::from_value(ego_initialize_response()).unwrap();
    let snapshot = capability_snapshot(&response).unwrap();
    assert!(snapshot.load && snapshot.list && snapshot.resume && snapshot.fork);
    assert!(snapshot.fork_at_message);
    assert!(snapshot.delete && snapshot.close && snapshot.prompt_image);
    assert!(snapshot.prompt_embedded_context && snapshot.mcp_http);
    assert!(!snapshot.prompt_audio);
    // v2 has no SSE transport.
    assert!(!snapshot.mcp_sse);
    // Both MCP transports are read from the recorded response: stdio carries
    // the default `tuicommander` server through tuic-bridge, http the opt-in.
    assert!(snapshot.mcp_stdio);
    assert!(!snapshot.client_boolean_config);
    assert_eq!(snapshot.availability(AcpOperation::McpHttp).reason, None);
    assert_eq!(snapshot.availability(AcpOperation::McpStdio).reason, None);
    // Form elicitation reads as available because this client now seats an
    // `elicitation/create` and lets a person answer it. It is a fact about
    // this side, so it does not move with the recorded response above.
    assert!(snapshot.client_form_elicitation);
    assert!(
        snapshot
            .availability(AcpOperation::ClientFormElicitation)
            .available
    );
    assert_eq!(
        snapshot
            .availability(AcpOperation::ClientBooleanConfig)
            .reason,
        Some(AcpUnavailableReason::ExcludedByContract)
    );
    assert_eq!(snapshot.ego_hold_version, Some(1));
    assert_eq!(snapshot.ego_compact_version, Some(1));
    assert!(snapshot.availability(AcpOperation::Pause).available);
    assert!(snapshot.availability(AcpOperation::ResumeTurn).available);
    assert_eq!(snapshot.protocol, ProtocolVersion::V2);
}

#[test]
fn absent_or_mismatched_capabilities_are_rejected_before_write() {
    let response: acp::InitializeResponse = serde_json::from_value(json!({
        "protocolVersion": 2,
        "info": {"name": "ego", "version": "1"},
        "capabilities": {}
    }))
    .unwrap();
    let snapshot = capability_snapshot(&response).unwrap();

    assert_eq!(
        snapshot.availability(AcpOperation::Load).reason,
        Some(AcpUnavailableReason::NotAdvertised)
    );
    assert_eq!(
        snapshot.availability(AcpOperation::Pause).reason,
        Some(AcpUnavailableReason::NotAdvertised)
    );
    assert_eq!(
        snapshot.availability(AcpOperation::Compact).reason,
        Some(AcpUnavailableReason::NotAdvertised)
    );

    let snapshot = capability_snapshot(&with_extensions(json!({
        "it.straus.ego/hold": {"version": 2, "pause": "_it.straus.ego/pause", "resume": "_it.straus.ego/resume"},
        "it.straus.ego/compact": {"version": 1, "method": "_it.straus.ego/compact"}
    })))
    .unwrap();
    assert_eq!(
        snapshot.availability(AcpOperation::Pause).reason,
        Some(AcpUnavailableReason::WrongExtensionVersion)
    );
    assert_eq!(
        snapshot.availability(AcpOperation::ResumeTurn).reason,
        Some(AcpUnavailableReason::WrongExtensionVersion)
    );
    assert!(snapshot.availability(AcpOperation::Compact).available);

    // A version this client knows, spelled with a method name it does not.
    // Guessing that `_it.straus.ego/hold` is `_it.straus.ego/pause` under another name is exactly
    // the guess the snapshot exists to refuse.
    let snapshot = capability_snapshot(&with_extensions(json!({
        "it.straus.ego/hold": {"version": 1, "pause": "_it.straus.ego/hold", "resume": "_it.straus.ego/resume"}
    })))
    .unwrap();
    assert_eq!(
        snapshot.availability(AcpOperation::Pause).reason,
        Some(AcpUnavailableReason::WrongExtensionVersion)
    );
    assert_eq!(snapshot.ego_hold_version, None);
}

/// The pinned client and the pinned agent agree about the extension.
///
/// The unit test above uses a hand-written response; this one takes the bytes
/// off the wire from the fixture agent, whose `ready` scenario is the recorded
/// ego shape. Without it, both ends of the check would be this repository's own
/// opinion of what ego sends — which is precisely how the shape went wrong.
#[tokio::test]
async fn the_agent_this_client_launches_advertises_the_hold_extension() {
    let fixture = acp_support::Fixture::with("ready");
    let snapshot = fixture.connect().await;
    let capabilities = snapshot
        .capabilities
        .expect("a ready connection is negotiated");

    assert_eq!(capabilities.ego_hold_version, Some(1));
    assert_eq!(capabilities.ego_compact_version, Some(1));
    assert!(capabilities.availability(AcpOperation::Pause).available);
    assert!(
        capabilities
            .availability(AcpOperation::ResumeTurn)
            .available
    );
    assert!(capabilities.availability(AcpOperation::Compact).available);
    assert!(capabilities.load && capabilities.list && capabilities.fork);

    fixture
        .manager
        .disconnect(snapshot.connection_id)
        .await
        .unwrap();
}
