//! Which transport serves AI Chat's `tuicommander` MCP server to ego: stdio
//! through the installed `tuic-bridge` by default, the loopback http listener
//! only when its setting is on (story 3236-3918).

use super::super::tests::test_state;
use super::install;

const PEER: &str = "550e8400-e29b-41d4-a716-446655440a01";

async fn eventually(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..500 {
        if ready() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{what} within 5s");
}

// Catches: the opt-in http transport listening by default (a new network
// surface nobody asked for), or the opt-in leaving ego without a listener.
#[tokio::test]
async fn the_http_mcp_listener_runs_only_when_its_setting_is_on() {
    let off = test_state();
    install(&off);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        off.acp.mcp_bridge().endpoint(),
        None,
        "the default binds no TCP port"
    );

    let on = test_state();
    on.config.write().ai_chat_mcp_http = true;
    install(&on);
    eventually("the opt-in listener", || {
        on.acp.mcp_bridge().endpoint().is_some()
    })
    .await;
    let url = on.acp.mcp_bridge().endpoint().unwrap();
    let address = url
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_suffix("/mcp"))
        .expect("a loopback /mcp url");
    assert!(address.starts_with("127.0.0.1:"), "{url}");
    tokio::net::TcpStream::connect(address)
        .await
        .expect("the listener accepts connections");
}

// Catches: an attended session given no MCP server (or an http one with no
// listener) when the bridge is installed and the opt-in is off.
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
