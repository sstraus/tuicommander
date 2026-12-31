//! The stdio `tuicommander` server AI Chat gives an agent without
//! MCP-over-ACP: the installed `tuic-bridge` for the peer. The loopback http
//! listener of story 3236-3918 was removed (Boss decision 2026-12-05).

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

// Catches: an attended session given an entry other than the installed bridge
// for its peer, or a bridge entry missing the paths or env ego needs.
#[test]
fn the_default_stdio_server_runs_the_installed_bridge_for_the_peer() {
    let bridge = crate::acp::StdioBridge {
        command: std::path::PathBuf::from(if cfg!(windows) {
            "C:\\tuic\\mcp-bridge\\abc\\tuic-bridge.exe"
        } else {
            "/tuic/mcp-bridge/abc/tuic-bridge"
        }),
        socket: Some(std::path::PathBuf::from("/tuic/tuic.sock")),
        config_dir: std::path::PathBuf::from("/tuic"),
        app_instance: None,
    };
    let server = crate::acp::tuicommander_stdio_mcp_server(&bridge, PEER, "tuicommander", false);
    let wire = serde_json::to_value(&server).unwrap();
    assert_eq!(wire["name"], "tuicommander");
    assert_eq!(wire["command"], bridge.command.to_string_lossy().as_ref());
    let env: Vec<(String, String)> = wire["env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap().to_owned(),
                entry["value"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        env,
        [
            ("TUIC_SESSION".to_owned(), PEER.to_owned()),
            ("TUIC_SOCKET".to_owned(), "/tuic/tuic.sock".to_owned()),
            ("TUIC_CONFIG_DIR".to_owned(), "/tuic".to_owned()),
        ]
    );
}

/// Catches starting a legacy TCP listener while installing the AI Chat MCP host.
/// Nextest isolates this process; inspect actual TCP sockets, not the MCP entry.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn installing_ai_chat_mcp_does_not_bind_tcp_with_either_legacy_setting() {
    use std::{collections::BTreeSet, net::TcpListener};

    fn listeners() -> BTreeSet<String> {
        let output = tuic_ipc::process::background_command("/usr/sbin/lsof")
            .args(["-nP", "-a", "-p"])
            .arg(std::process::id().to_string())
            .args(["-iTCP", "-sTCP:LISTEN", "-Fn"])
            .output()
            .expect("inspect this test process's TCP listeners");
        let stdout = std::str::from_utf8(&output.stdout).expect("lsof field output");
        assert!(output.status.success() || (output.status.code() == Some(1) && stdout.is_empty()));
        assert!(output.stderr.is_empty(), "{:?}", output);
        stdout
            .lines()
            .filter_map(|line| line.strip_prefix('n').map(str::to_owned))
            .collect()
    }

    // Positive control: an empty or mis-scoped lsof result cannot pass the test.
    let control = TcpListener::bind("127.0.0.1:0").unwrap();
    let baseline = listeners();
    assert!(baseline.contains(&control.local_addr().unwrap().to_string()));
    for legacy in [false, true] {
        let state = super::super::tests::test_state();
        let dir = tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap();
        std::fs::write(
            dir.path().join("config.json"),
            serde_json::json!({"ai_chat_mcp_http": legacy, "ide": "saved-ide"}).to_string(),
        )
        .unwrap();
        let config = {
            let _guard = crate::config::set_config_dir_override(dir.path().into());
            crate::config::load_app_config()
        };
        assert_eq!(config.ide, "saved-ide");
        *state.config.write() = config;
        super::install(&state);
        // The removed listener started on a spawned task, not inline in install.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(listeners(), baseline, "legacy setting: {legacy}");
    }
}
