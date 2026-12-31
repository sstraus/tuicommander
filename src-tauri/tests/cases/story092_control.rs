//! Story092 batch 5b: the controls that steer a session rather than drive it.
//!
//! `session/set_config_option` is ACP's; `_it.straus.ego/pause`, `_it.straus.ego/resume` and
//! `_it.straus.ego/compact` are ego's, advertised under `agentCapabilities._meta["it.straus.ego/*"]` and
//! present only because ego is on the other end. All four share one property
//! that the tests below are built around: the agent is the authority, and this
//! client's job is to refuse locally exactly what the agent could never honour,
//! then to record what the agent said without softening it.
//!
//! Two answers in particular are not failures and must not be treated as such.
//! A hold that reports `pending` means the request is on record and the turn
//! has not reached a boundary yet — only `paused` says nothing more runs. And a
//! compaction whose publication is uncertain is not a compaction to retry: a
//! second attempt risks a second successor for one source.

use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpAttachmentState, AcpClientErrorCode, AcpClientEvent, AcpCompactReceipt, AcpEventEnvelope,
    AcpHoldState, AcpTargetPublication, EgoCompactRequest, EgoHoldRequest,
};

use crate::acp_support;

use acp_support::{Fixture, authority, text, until};

/// The session ego 0.4.23 compacted in the `compact` recording.
const COMPACTED: &str = "97ab7d62-5910-5636-979a-4f6c45722f89";
/// The request ids the recordings carry, so the wire is asserted against them.
const PAUSE_REQUEST: &str = "8436f042-2764-4d4c-b0a0-4e7f6e8cd374";
const RESUME_REQUEST: &str = "2c0f16e2-d6b8-4f1a-bb5e-c5328829dec9";
const COMPACT_REQUEST: &str = "8079f015-520a-488b-8dfd-3cb563b638be";

fn config(
    session_id: &acp::SessionId,
    id: &str,
    value: acp::SessionConfigOptionValue,
) -> acp::SetSessionConfigOptionRequest {
    acp::SetSessionConfigOptionRequest::new(
        session_id.clone(),
        acp::SessionConfigId::new(id),
        value,
    )
}

fn value(id: &str) -> acp::SessionConfigOptionValue {
    acp::SessionConfigOptionValue::id(acp::SessionConfigValueId::new(id))
}

/// The ids of a config set, in the order the agent listed them.
fn ids(options: &[acp::SessionConfigOption]) -> Vec<&str> {
    options
        .iter()
        .map(|option| option.config_id.0.as_ref())
        .collect()
}

/// The current value of a select, or `None` if that option is not one.
fn current(options: &[acp::SessionConfigOption], id: &str) -> Option<String> {
    let option = options
        .iter()
        .find(|option| option.config_id.0.as_ref() == id)?;
    match &option.kind {
        acp::SessionConfigKind::Select(select) => Some(select.current_value.0.to_string()),
        _ => None,
    }
}

/// Every attachment state the stream reported, in order.
fn states(seen: &[AcpEventEnvelope]) -> Vec<AcpAttachmentState> {
    seen.iter()
        .filter_map(|event| match event.event {
            AcpClientEvent::AttachmentState { state } => Some(state),
            _ => None,
        })
        .collect()
}

fn hold(session_id: &acp::SessionId, request_id: &str) -> EgoHoldRequest {
    EgoHoldRequest {
        session_id: session_id.clone(),
        request_id: request_id.parse().expect("a request id"),
    }
}

/// One option is set, the whole set comes back, and the refusals never fly.
///
/// The refusals are asserted by what the scenario reads next: each of them
/// happens before the one valid call, and the scenario's next `expect` is that
/// valid call. A client that had forwarded any of them would be caught there,
/// naming the frame it should never have written.
#[tokio::test]
async fn one_option_is_set_the_whole_set_comes_back_and_the_refused_ones_never_fly() {
    let fixture = Fixture::with("config-set");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id.clone();
    assert_eq!(
        ids(&session.config_options),
        ["model", "effort", "mode", "sandbox"]
    );

    // An option this session never offered.
    let error = fixture
        .manager
        .set_config_option(
            connection.connection_id,
            config(&session_id, "nonesuch", value("whatever")),
        )
        .await
        .expect_err("an option that was never offered is not settable");
    assert_eq!(error.code, AcpClientErrorCode::CapabilityUnavailable);
    assert!(
        error.message.contains("nonesuch"),
        "the refusal names the option it refused: {error:?}"
    );

    // A value outside the offer this option published.
    let error = fixture
        .manager
        .set_config_option(
            connection.connection_id,
            config(&session_id, "model", value("haiku")),
        )
        .await
        .expect_err("a value the offer does not list has no meaning to send");
    assert_eq!(error.code, AcpClientErrorCode::CapabilityUnavailable);
    assert!(
        error.message.contains("haiku"),
        "the refusal names the value it refused: {error:?}"
    );

    // A select handed the wrong shape of value.
    let error = fixture
        .manager
        .set_config_option(
            connection.connection_id,
            config(
                &session_id,
                "model",
                acp::SessionConfigOptionValue::boolean(true),
            ),
        )
        .await
        .expect_err("a select takes a value id");
    assert_eq!(error.code, AcpClientErrorCode::InvalidInput);

    // The one that is real.
    assert_eq!(
        current(&session.config_options, "effort").as_deref(),
        Some("medium")
    );
    let options = fixture
        .manager
        .set_config_option(
            connection.connection_id,
            config(&session_id, "effort", value("low")),
        )
        .await
        .expect("session/set_config_option");

    // The whole set is taken, as ego answered it, not the one option patched
    // into the offer: `mode` came back as ego holds it, not as offered.
    assert_eq!(ids(&options), ["model", "effort", "mode", "sandbox"]);
    assert_eq!(current(&options, "effort").as_deref(), Some("low"));
    assert_eq!(
        current(&options, "model").as_deref(),
        Some("anthropic/claude-opus-5-5")
    );

    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(
        snapshot.attachments[0].config_options, options,
        "the attachment holds exactly what the caller was told"
    );

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A pause that has not landed is `pending`; it lands at the turn's next
/// boundary and the turn ends paused; a resume releases the hold.
///
/// All three are reported as ego reported them (recording `hold`). `pending`
/// is the interesting one: it means the hold is recorded and the turn is still
/// running, so a host that rendered it as "paused" would be telling a person
/// that nothing more will happen while the model is still producing output.
#[tokio::test]
async fn a_pause_is_pending_until_the_turn_ends_paused_and_a_resume_releases_it() {
    let fixture = Fixture::with("ego-hold");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id.clone();

    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .prompt(
            connection.connection_id,
            session_id.clone(),
            vec![text("hello")],
        )
        .await
        .expect("session/prompt");

    // A nil request id is the value ego rejects outright, and the one a caller
    // reaches by default-constructing rather than deciding. Refused before the
    // write, so the scenario's next frame is still the real pause.
    let error = fixture
        .manager
        .pause_turn(
            connection.connection_id,
            EgoHoldRequest {
                session_id: session_id.clone(),
                request_id: uuid::Uuid::nil(),
            },
        )
        .await
        .expect_err("a nil request id names no attempt");
    assert_eq!(error.code, AcpClientErrorCode::InvalidInput);

    let paused = fixture
        .manager
        .pause_turn(connection.connection_id, hold(&session_id, PAUSE_REQUEST))
        .await
        .expect("_it.straus.ego/pause");
    assert_eq!(paused.state, AcpHoldState::Pending);
    assert_eq!(paused.session_id, session_id);
    assert_eq!(paused.request_id.to_string(), PAUSE_REQUEST);

    // The RPC still returns Pending when the actor has already seen the
    // boundary. Only an earlier reply can publish the intermediate state.
    let seen = until(&mut stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await;
    assert!(
        matches!(
            states(&seen).as_slice(),
            [AcpAttachmentState::Idle]
                | [AcpAttachmentState::Idle, AcpAttachmentState::PausePending]
        ),
        "{seen:?}"
    );
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(snapshot.attachments[0].state, AcpAttachmentState::Paused);

    let resumed = fixture
        .manager
        .resume_turn(connection.connection_id, hold(&session_id, RESUME_REQUEST))
        .await
        .expect("_it.straus.ego/resume");
    assert_eq!(resumed.state, AcpHoldState::Running);
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(
        snapshot.attachments[0].state,
        AcpAttachmentState::Idle,
        "a released hold with no running turn is idle, ready for the next prompt"
    );

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// A published compaction is a receipt, not a retry, and the session keeps its
/// id: on v2 ego continues the same session in the compacted successor.
#[tokio::test]
async fn a_published_compaction_keeps_the_session_and_is_never_retry_safe() {
    let fixture = Fixture::with("ego-compact");
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id.clone();

    let receipt = fixture
        .manager
        .compact(
            connection.connection_id,
            EgoCompactRequest {
                session_id: session_id.clone(),
                request_id: COMPACT_REQUEST.parse().expect("a request id"),
            },
        )
        .await
        .expect("_it.straus.ego/compact");
    let AcpCompactReceipt::Extension(receipt) = receipt else {
        panic!("ego compacts with its extension: {receipt:?}");
    };

    assert_eq!(receipt.session_id, session_id);
    assert_eq!(receipt.source_seq, 27);
    assert!(matches!(
        receipt.publication,
        AcpTargetPublication::PublishedDurably { .. }
    ));
    assert!(
        !receipt.publication.retry_safe(),
        "a successor that exists must not be asked for a second time"
    );

    // Nothing moved: the source is still the only session this connection has.
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(snapshot.attachments.len(), 1);
    assert_eq!(snapshot.attachments[0].session_id.0.as_ref(), COMPACTED);
    assert_eq!(snapshot.attachments[0].state, AcpAttachmentState::Idle);

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// An agent that is not ego has no control methods, and none are attempted.
///
/// The refusal is read off the immutable snapshot taken at `initialize`, so it
/// costs no round trip and cannot change under a caller who retries. The
/// scenario proves the second half: it ends on `expect_no_frame`, which fails
/// by naming any frame these three calls should never have written.
#[tokio::test]
async fn an_agent_without_the_ego_extensions_refuses_every_control_before_the_wire() {
    let fixture = Fixture::with("no-ego-extensions");
    let connection = fixture.connect().await;
    let capabilities = connection
        .capabilities
        .as_ref()
        .expect("an initialized connection has a snapshot");
    assert_eq!(capabilities.ego_hold_version, None);
    assert_eq!(capabilities.ego_compact_version, None);

    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    let session_id = session.session_id.clone();

    for error in [
        fixture
            .manager
            .pause_turn(connection.connection_id, hold(&session_id, PAUSE_REQUEST))
            .await
            .expect_err("there is no pause method to call"),
        fixture
            .manager
            .resume_turn(connection.connection_id, hold(&session_id, PAUSE_REQUEST))
            .await
            .expect_err("there is no resume method to call"),
        fixture
            .manager
            .compact(
                connection.connection_id,
                EgoCompactRequest {
                    session_id: session_id.clone(),
                    request_id: COMPACT_REQUEST.parse().expect("a request id"),
                },
            )
            .await
            .expect_err("there is no compact method to call"),
    ] {
        assert_eq!(error.code, AcpClientErrorCode::CapabilityUnavailable);
        assert!(
            !error.retryable,
            "the snapshot it was refused from does not change: {error:?}"
        );
    }

    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// Catches: pre-prompt offers are journaled but never made settable or published.
#[tokio::test]
async fn async_config_offer_is_published_and_settable_without_a_prompt() {
    let fixture = Fixture::with("async-config");
    let connection = fixture.connect().await;
    let first = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .unwrap();
    assert_eq!(
        first.config_options,
        [] as [tuicommander_lib::acp::schema::SessionConfigOption; 0]
    );
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .unwrap();
    let other = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .unwrap();
    until(&mut stream, |event| matches!(event, AcpClientEvent::SessionUpdate { update } if matches!(&**update, acp::SessionUpdate::ConfigOptionUpdate(_)))).await;
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert_eq!(
        snapshot
            .attachments
            .iter()
            .find(|a| a.session_id == other.session_id)
            .unwrap()
            .config_options,
        [] as [tuicommander_lib::acp::schema::SessionConfigOption; 0]
    );
    let offered = snapshot
        .attachments
        .iter()
        .find(|a| a.session_id == first.session_id)
        .unwrap();
    assert_eq!(
        ids(&offered.config_options),
        ["model", "effort", "mode", "sandbox"]
    );
    assert_eq!(
        current(&offered.config_options, "effort").as_deref(),
        Some("medium")
    );
    let options = fixture
        .manager
        .set_config_option(
            connection.connection_id,
            config(&first.session_id, "effort", value("low")),
        )
        .await
        .expect("an offered value is forwarded");
    assert_eq!(ids(&options), ["model", "effort", "mode", "sandbox"]);
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    assert!(
        snapshot
            .attachments
            .iter()
            .find(|a| a.session_id == other.session_id)
            .is_some_and(|a| a.config_options.is_empty()),
        "the offer for one session never reaches another"
    );
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
}

/// Opens a session whose settings ego is still measuring, reads it while
/// pending, then releases the one config update behind a `session/list`
/// barrier and returns the snapshot after it.
async fn pending_session(
    scenario: &str,
) -> (Fixture, tuicommander_lib::acp::AcpAttachmentSnapshot) {
    let fixture = Fixture::with(scenario);
    let connection = fixture.connect().await;
    let session = fixture
        .manager
        .new_session(connection.connection_id, authority(fixture.root()))
        .await
        .expect("session/new");
    assert!(
        session.config_pending,
        "the answer said the offer is pending"
    );
    assert_eq!(session.config_options, [] as [acp::SessionConfigOption; 0]);
    let mut stream = fixture
        .manager
        .subscribe(connection.connection_id, 0)
        .expect("subscribe");
    fixture
        .manager
        .list_sessions(
            connection.connection_id,
            acp::ListSessionsRequest::default(),
        )
        .await
        .expect("barrier");
    until(&mut stream, |event| {
        matches!(event, AcpClientEvent::SessionUpdate { update }
            if matches!(&**update, acp::SessionUpdate::ConfigOptionUpdate(_)))
    })
    .await;
    let snapshot = fixture.manager.snapshot(connection.connection_id).unwrap();
    let attachment = snapshot.attachments[0].clone();
    fixture
        .manager
        .disconnect(connection.connection_id)
        .await
        .unwrap();
    (fixture, attachment)
}

// Catches: a session answered while ego measures its settings shown as having
// no settings at all, or the pending state outliving the offer that ends it.
// Recorded from ego 0.4.27 (recording `config`).
#[tokio::test]
async fn a_pending_config_offer_is_filled_by_the_one_update_that_follows() {
    let (_fixture, attachment) = pending_session("session-new-config-pending").await;
    assert!(!attachment.config_pending);
    assert_eq!(
        ids(&attachment.config_options),
        ["model", "effort", "mode", "sandbox"]
    );
    assert_eq!(attachment.config_failure, None);
}

// Catches: a failed measurement leaving the session pending forever, or its
// reason dropped so the person never learns why there are no settings.
#[tokio::test]
async fn a_pending_config_offer_that_fails_reports_why() {
    let (_fixture, attachment) = pending_session("session-new-config-failed").await;
    assert!(!attachment.config_pending);
    assert_eq!(
        attachment.config_options,
        [] as [acp::SessionConfigOption; 0]
    );
    let failure = attachment.config_failure.expect("the failure is kept");
    assert!(failure.contains("sandbox measurement failed"), "{failure}");
}
