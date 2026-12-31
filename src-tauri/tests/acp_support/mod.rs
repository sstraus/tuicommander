//! Shared setup for the ACP client tests.
//!
//! `tests/fixtures/acp/ego-0.4.23-v2-initialize.json` is what a real ego
//! 0.4.23 answered a v2 `initialize`, and every agent frame a scenario replays
//! comes from a recording under `tests/fixtures/acp/recordings/`
//! (`scripts/acp-fixtures/`, README in that folder). Editing either here to
//! make a test pass would turn the recording into a wish.
//!
//! Every ACP test needs the same three things: a root directory, a scenario
//! inside it for the fixture agent to run, and a manager pointed at that agent.
//! They are here so a scenario name is the only thing a test has to say, and so
//! the root outlives the manager — a `TempDir` dropped early deletes the
//! directory the child is still running in, which fails as a protocol error
//! somewhere far from the cause.
//!
//! Compiled once by the integration target and shared by its ACP test modules.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use tuic_ipc::paths::CanonicalPath as _;

use std::sync::Arc;

use tempfile::TempDir;
use tuicommander_lib::acp::schema as acp;
use tuicommander_lib::acp::{
    AcpClientEvent, AcpClientManager, AcpConnectRequest, AcpConnectionSnapshot, AcpEventEnvelope,
    AcpEventStream, AcpSessionAuthority, EgoAcpConfig, McpBridgeError, McpBridgeHost, McpNotify,
    McpReply,
};

pub struct Fixture {
    root: TempDir,
    pub manager: AcpClientManager,
}

impl Fixture {
    /// A manager whose agent will run `tests/fixtures/acp/<scenario>.jsonl`.
    ///
    /// `ego-0.4.23-v2-initialize.json` (and the older
    /// `ego-0.4.21-v2-initialize.json` some scenarios still replay) travel with
    /// every scenario because most of them want the same recorded ego
    /// capabilities and no scenario should have to carry its own copy.
    pub fn with(scenario: &str) -> Self {
        let root = TempDir::new_in(tuic_test_support::test_temp_root()).expect("ACP root");
        let fixtures = Path::new("tests/fixtures/acp");
        for (from, to) in [
            (format!("{scenario}.jsonl"), "scenario.jsonl"),
            (
                "ego-0.4.23-v2-initialize.json".to_owned(),
                "ego-0.4.23-v2-initialize.json",
            ),
            (
                "ego-0.4.21-v2-initialize.json".to_owned(),
                "ego-0.4.21-v2-initialize.json",
            ),
            (
                "ego-0.4.25-v2-initialize.json".to_owned(),
                "ego-0.4.25-v2-initialize.json",
            ),
        ] {
            std::fs::copy(fixtures.join(&from), root.path().join(to))
                .unwrap_or_else(|error| panic!("scenario {scenario}: {from}: {error}"));
        }
        Self {
            root,
            manager: AcpClientManager::new(),
        }
    }

    pub fn root(&self) -> PathBuf {
        self.root
            .path()
            .canonical_path()
            .expect("canonical fixture root")
    }

    /// The launch authority every scenario runs under: the fixture agent, and
    /// nothing a request could name.
    #[must_use]
    pub fn config() -> EgoAcpConfig {
        EgoAcpConfig {
            executable: fixture_agent(),
            profile: String::new(),
            master_prompt: String::new(),
            ai_chat: false,
        }
    }

    /// Give attended sessions the installed-bridge stdio server, and fill in the
    /// scenario's `"$stdio_server"` with exactly the entry this host builds for
    /// `peer`, because its paths are the host's.
    pub fn use_stdio_bridge(&self, peer: &str) {
        let bridge = tuicommander_lib::acp::StdioBridge {
            command: absolute("/opt/tuic/mcp-bridge/abc/tuic-bridge"),
            socket: Some(absolute("/opt/tuic/mcp.sock")),
            config_dir: absolute("/opt/tuic"),
            app_instance: None,
        };
        let expected =
            serde_json::to_string(&tuicommander_lib::acp::tuicommander_stdio_mcp_server(
                &bridge,
                peer,
                "tuicommander",
                false,
            ))
            .unwrap();
        let scenario = self.root().join("scenario.jsonl");
        let text = std::fs::read_to_string(&scenario).unwrap();
        std::fs::write(&scenario, text.replace("\"$stdio_server\"", &expected)).unwrap();
        self.manager
            .set_stdio_bridge(Some(Arc::new(move || Some(bridge.clone()))));
    }

    /// Answer MCP as `host` on the connections this manager opens from now on.
    pub fn set_host(&self, host: Arc<dyn McpBridgeHost>) {
        self.manager.set_mcp_host(host);
    }

    pub async fn connect(&self) -> AcpConnectionSnapshot {
        self.manager
            .connect(
                &Self::config(),
                AcpConnectRequest {
                    root: self.root(),
                    env: None,
                },
            )
            .await
            .expect("connect")
    }
}

/// A host that opens connections and answers nothing: for tests whose subject is
/// what the session is *given*, not what the server says.
pub struct SilentHost;

impl McpBridgeHost for SilentHost {
    fn has_inbox_subscriber(&self, _peer_id: &str) -> bool {
        false
    }

    fn connect(
        &self,
        _peer_id: Option<&str>,
        _notify: McpNotify,
    ) -> Result<String, McpBridgeError> {
        Ok("silent".to_owned())
    }

    fn message(
        &self,
        _connection_id: &str,
        method: String,
        _params: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> McpReply {
        Box::pin(async move { Err(McpBridgeError::new(-32601, format!("no {method}"))) })
    }

    fn notification(
        &self,
        _connection_id: &str,
        _method: String,
        _params: Option<serde_json::Map<String, serde_json::Value>>,
    ) {
    }

    fn disconnect(&self, _connection_id: &str) {}
}

#[must_use]
pub fn fixture_agent() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tuic-acp-fixture-agent"))
}

/// An absolute path on this host, written once in `/` form.
///
/// The ACP launch checks its paths with `Path::is_absolute`, which answers for
/// the host and is right to: the ego binary and the worktree are on this
/// machine. On Windows a leading `/` is merely rooted, so a POSIX-spelled path
/// is rejected there before a test reaches its subject.
#[must_use]
pub fn absolute(path: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{}", path.replace('/', "\\")))
    } else {
        PathBuf::from(path)
    }
}

/// A session request for one directory and nothing else.
#[must_use]
pub fn authority(cwd: PathBuf) -> AcpSessionAuthority {
    AcpSessionAuthority {
        cwd,
        additional_directories: Vec::new(),
        mcp_servers: Vec::new(),
    }
}

#[must_use]
pub fn text(body: &str) -> acp::ContentBlock {
    acp::ContentBlock::Text(acp::TextContent::new(body))
}

/// The text of an agent message chunk, or `None` for anything else.
#[must_use]
pub fn chunk(envelope: &AcpEventEnvelope) -> Option<String> {
    let AcpClientEvent::SessionUpdate { update } = &envelope.event else {
        return None;
    };
    let acp::SessionUpdate::AgentMessageChunk(chunk) = &**update else {
        return None;
    };
    match &chunk.content {
        acp::ContentBlock::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

/// How long to wait for an event before calling it a failure.
///
/// Bounded on purpose. The failure these tests are built to catch is a request
/// that is never answered, and an unbounded wait turns that into a hang: the
/// agent waits for the client, the client waits for the agent, and the test
/// waits for both with nothing to say about why.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Read events until one of them matches, and hand back everything seen.
pub async fn until(
    stream: &mut AcpEventStream,
    wanted: impl Fn(&AcpClientEvent) -> bool,
) -> Vec<AcpEventEnvelope> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(PATIENCE, stream.recv())
            .await
            .unwrap_or_else(|_| panic!("no further event within {PATIENCE:?}; saw {seen:?}"));
        let Some(event) = event else {
            panic!("the stream ended before the awaited event; saw {seen:?}");
        };
        let event = event.expect("no gap on a stream subscribed from the start");
        let done = wanted(&event.event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// Read events until the turn settles, and hand back everything seen.
///
/// Waiting for the settlement rather than for a count is what makes this
/// deterministic: the scenario decides when the turn ends, and the test reads
/// exactly that far.
pub async fn until_settled(stream: &mut AcpEventStream) -> Vec<AcpEventEnvelope> {
    until(stream, |event| {
        matches!(event, AcpClientEvent::TurnSettled { .. })
    })
    .await
}
