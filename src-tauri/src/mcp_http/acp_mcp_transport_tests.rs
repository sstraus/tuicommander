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
    let server = crate::acp::tuicommander_stdio_mcp_server(&bridge, PEER);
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
