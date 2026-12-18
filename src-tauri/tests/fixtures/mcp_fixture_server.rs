//! A deterministic MCP server over stdio, for the `mcp_proxy::stdio_client` tests.
//!
//! Those tests used to write a `#!/bin/sh` script to a temp file and run
//! `sh <script>`, with `sed` pulling the method and the id out of each request
//! line. `sh` and `sed` are not Windows programs: the nine tests that did this
//! passed on GitHub's `windows-latest` only because that image carries
//! `C:\Program Files\Git\usr\bin` on `PATH`. On a Windows machine without it
//! every one of them failed to spawn, so the Windows job proved nothing about
//! the stdio client. Measured 2026-09-16 on a real Windows 11 box: 9 failures,
//! all of them the spawn.
//!
//! One binary replaces the eight scripts. Each scenario is named on the command
//! line and is the same dispatch the script was — read a request line, answer
//! by method — written once, in the language the rest of the suite is in.
//!
//! It is a test fixture, not a product binary: Tauri bundling lists production
//! binaries and sidecars explicitly, so this target never ships.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

fn main() {
    let scenario = std::env::args()
        .nth(1)
        .expect("usage: tuic-mcp-fixture-server <scenario>");

    // The descendant `mute-with-descendant` leaves behind: it holds the inherited
    // stdout and stderr and never reads stdin. Bounded, so a failed test cannot
    // leave it running for long.
    if scenario == "hold-pipes" {
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }

    // Read once, as the shell scripts did: the value a scenario reports is the
    // one the parent set when it spawned this process.
    let env_var = std::env::var("TUIC_TEST_ENV_VAR").unwrap_or_default();

    // `protocol-offer-probe` answers a question about a *past* request, so it
    // needs one bit of memory across the loop.
    let mut offered = "wrong";
    let mut muted_health_probes = 0_u64;
    let mut tools_list_calls = 0_u64;

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.expect("read a request line");
        let request: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("{scenario}: not a JSON-RPC frame: {line:?} ({e})"));
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = request.get("id").cloned().unwrap_or(Value::Null);

        match (scenario.as_str(), method) {
            // ---------------------------------------------------------------
            ("minimal", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("minimal", "notifications/initialized") => {}
            ("minimal", "tools/list") => {
                reply(&id, json!({"tools": [tool("echo", "Echo tool")]}));
            }
            ("minimal", "tools/call") => reply(&id, echoed("echoed")),
            // The only scenario with a default arm. The others answer the
            // methods their test drives and stay silent otherwise, which is
            // what their `case` did.
            ("minimal", _) => {
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": "Method not found"},
                }));
            }

            ("nested-arguments", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("nested-arguments", "tools/list") => {
                reply(&id, json!({"tools": [tool("echo", "Echo arguments")]}));
            }
            ("nested-arguments", "tools/call") => {
                let params = &request["params"];
                assert_eq!(params["name"], "echo");
                let args = params.get("arguments").expect("tool call arguments");
                reply(
                    &id,
                    json!({"content": [], "structuredContent": args, "isError": false}),
                );
            }
            ("nested-arguments", _) => {}

            ("result-compatibility", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("result-compatibility", "tools/list") => {
                reply(
                    &id,
                    json!({"tools": [tool("probe", "Probe result handling")]}),
                );
            }
            ("result-compatibility", "tools/call") => {
                match request["params"]["arguments"]["reply"].as_str() {
                    Some("null") => reply(&id, Value::Null),
                    Some("missing") => emit(&json!({
                        "jsonrpc": "2.0", "id": id, "legacy": {"kept": true}
                    })),
                    other => panic!("unexpected result probe: {other:?}"),
                }
            }
            ("result-compatibility", _) => {}

            ("delayed-tool-call", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("delayed-tool-call", "tools/list") => {
                reply(&id, json!({"tools": [tool("echo", "Delayed echo")]}));
            }
            ("delayed-tool-call", "tools/call") => {
                let args = &request["params"]["arguments"];
                std::thread::sleep(std::time::Duration::from_millis(
                    args["delay_ms"].as_u64().unwrap(),
                ));
                reply(&id, echoed(args["message"].as_str().unwrap()));
            }
            ("delayed-tool-call", _) => {}

            // An owned fault-injection server: calls arm unanswered health
            // requests; a fresh process starts responsive and reports its pid.
            ("mute-health-probes", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("mute-health-probes", "tools/list") => {
                if muted_health_probes > 0 {
                    muted_health_probes -= 1;
                } else {
                    reply(&id, json!({"tools": [tool("probe", "Process identity")]}));
                }
            }
            ("mute-health-probes", "tools/call") => {
                muted_health_probes = request["params"]["arguments"]["mute_probes"]
                    .as_u64()
                    .unwrap_or(muted_health_probes);
                reply(&id, echoed(&std::process::id().to_string()));
            }
            ("mute-health-probes", _) => {}

            // A real crash/recovery probe. Each process reports its own pid.
            ("crash-on-call", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("crash-on-call", "tools/list") => {
                reply(&id, json!({"tools": [tool("probe", "Process identity")]}));
            }
            ("crash-on-call", "tools/call") => {
                if request["params"]["arguments"]["crash"] == true {
                    std::process::exit(0);
                }
                reply(&id, echoed(&std::process::id().to_string()));
            }
            ("crash-on-call", _) => {}

            // ---------------------------------------------------------------
            ("protocol-offer-probe", "initialize") => {
                if line.contains("\"protocolVersion\":\"2025-11-25\"") {
                    offered = "legacy";
                }
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("protocol-offer-probe", "tools/list") => {
                reply(
                    &id,
                    json!({"tools": [tool(offered, "Protocol offer probe")]}),
                );
            }

            // ---------------------------------------------------------------
            ("exit-after-handshake" | "delayed-exit-after-handshake", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({})));
            }
            ("exit-after-handshake" | "delayed-exit-after-handshake", "tools/list") => {
                reply(&id, json!({"tools": []}));
                if scenario == "delayed-exit-after-handshake" {
                    // Reproduce an exit that outlasts a fixed 200 ms observation wait.
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                std::process::exit(0);
            }

            // ---------------------------------------------------------------
            ("env-tool-name", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({})));
            }
            ("env-tool-name", "tools/list") => {
                reply(&id, json!({"tools": [tool(&env_var, "d")]}));
            }

            // ---------------------------------------------------------------
            ("notify-once", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("notify-once", "notifications/initialized") => {
                // A server notification, which has no id. This is what used to
                // make the client report "0 tools".
                emit(&json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
            }
            ("notify-once", "tools/list") => {
                reply(
                    &id,
                    json!({"tools": [tool("alpha", "A"), tool("beta", "B")]}),
                );
            }
            ("notify-once", "tools/call") => reply(&id, echoed("ok")),

            // ---------------------------------------------------------------
            ("notify-thrice", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("notify-thrice", "notifications/initialized") => {
                emit(&json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/progress",
                    "params": {"token": "abc"},
                }));
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/message",
                    "params": {"level": "info", "data": "starting"},
                }));
            }
            ("notify-thrice", "tools/list") => {
                reply(&id, json!({"tools": [tool("gamma", "G")]}));
            }
            ("notify-thrice", "tools/call") => reply(&id, echoed("ok")),

            // ---------------------------------------------------------------
            ("chatty", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("chatty", "notifications/initialized") => {
                for n in 0..500 {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/message",
                        "params": {"level": "info", "n": n},
                    }));
                }
            }
            ("chatty", "tools/list") => {
                reply(&id, json!({"tools": [tool("delta", "D")]}));
            }

            // ---------------------------------------------------------------
            ("mute-tool-call", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("mute-tool-call", "tools/list") => {
                reply(&id, json!({"tools": [tool("hang", "H")]}));
            }
            // Silence. The upstream is alive and will never answer.
            ("mute-tool-call", "tools/call") => {}

            // ---------------------------------------------------------------
            // A launcher: the call starts a descendant that inherits stdout and
            // stderr, writes `<own pid> <descendant pid>` to `pid_file`, and never
            // answers.
            ("mute-with-descendant", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("mute-with-descendant", "tools/list") => {
                reply(&id, json!({"tools": [tool("hang", "H")]}));
            }
            ("mute-with-descendant", "tools/call") => {
                let descendant =
                    tuic_ipc::process::background_command(std::env::current_exe().unwrap())
                        .arg("hold-pipes")
                        .stdin(std::process::Stdio::null())
                        .spawn()
                        .expect("spawn the descendant");
                let pid_file = std::path::PathBuf::from(
                    request["params"]["arguments"]["pid_file"].as_str().unwrap(),
                );
                let partial = pid_file.with_extension("partial");
                std::fs::write(
                    &partial,
                    format!("{} {}", std::process::id(), descendant.id()),
                )
                .unwrap();
                std::fs::rename(&partial, &pid_file).unwrap();
            }

            // ---------------------------------------------------------------
            // Every call writes 2 MiB to stderr with no newline, then answers.
            // `end_line` ends the stderr line after the flood.
            ("stderr-flood", "initialize") => {
                reply(&id, initialize_result("2025-11-25", json!({"tools": {}})));
            }
            ("stderr-flood", "tools/list") => {
                reply(&id, json!({"tools": [tool("flood", "F")]}));
            }
            ("stderr-flood", "tools/call") => {
                let mut stderr = std::io::stderr();
                stderr.write_all(&vec![b'x'; 2 * 1024 * 1024]).unwrap();
                if request["params"]["arguments"]["end_line"] == true {
                    stderr.write_all(b"\n").unwrap();
                }
                stderr.flush().unwrap();
                reply(&id, echoed("ok"));
            }

            // ---------------------------------------------------------------
            // Writes a non-JSON line to stdout before every reply, as a server
            // that prints a banner or a log line there does.
            ("banner-on-stdout", "initialize") => {
                println!("Server booting, not a JSON-RPC frame");
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("banner-on-stdout", "tools/list") => {
                println!("listing tools");
                reply(&id, json!({"tools": [tool("echo", "Echo tool")]}));
            }
            ("banner-on-stdout", "tools/call") => reply(&id, echoed("ok")),

            // Two pages of tools: the first carries `nextCursor`.
            ("paginated-tools", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("paginated-tools", "tools/list") => {
                if request["params"]["cursor"] == "page-2" {
                    reply(&id, json!({"tools": [tool("beta", "B")]}));
                } else {
                    reply(
                        &id,
                        json!({"tools": [tool("alpha", "A")], "nextCursor": "page-2"}),
                    );
                }
            }

            // Explains itself on stderr, then dies before answering `initialize`.
            ("stderr-then-exit", "initialize") => {
                eprintln!("fatal: bad config");
                std::thread::sleep(std::time::Duration::from_millis(200));
                std::process::exit(1);
            }

            // Answers every request with a JSON-RPC error, except the first
            // `tools/list` (the handshake).
            ("rpc-errors", "initialize") => {
                reply(&id, initialize_result("2025-03-26", json!({"tools": {}})));
            }
            ("rpc-errors", "tools/list") => {
                tools_list_calls += 1;
                if tools_list_calls == 1 {
                    reply(&id, json!({"tools": [tool("echo", "Echo tool")]}));
                } else {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32603, "message": "tools unavailable"},
                    }));
                }
            }
            ("rpc-errors", "tools/call") => {
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32000, "message": "tool exploded"},
                }));
            }

            // ---------------------------------------------------------------
            // A method the scenario has nothing to say about. The shell scripts
            // ignored these; only `minimal` had a default arm, and it is above.
            (
                "protocol-offer-probe"
                | "exit-after-handshake"
                | "delayed-exit-after-handshake"
                | "env-tool-name"
                | "notify-once"
                | "notify-thrice"
                | "chatty"
                | "mute-tool-call"
                | "mute-with-descendant"
                | "stderr-flood"
                | "banner-on-stdout"
                | "paginated-tools"
                | "stderr-then-exit"
                | "rpc-errors",
                _,
            ) => {}
            (unknown, _) => panic!("unknown scenario {unknown:?}"),
        }
    }
}

/// The `initialize` result every scenario returns, minus the two fields they
/// disagree about.
fn initialize_result(protocol: &str, capabilities: Value) -> Value {
    json!({
        "protocolVersion": protocol,
        "capabilities": capabilities,
        "serverInfo": {"name": "test", "version": "1.0"},
    })
}

/// One tool, with the empty object schema these tests never look at.
fn tool(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object"},
    })
}

/// The `tools/call` result shape.
fn echoed(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": false})
}

/// Answer a request that carried an id.
fn reply(id: &Value, result: Value) {
    emit(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

/// One frame, one line, flushed. The client reads line by line and the parent
/// is blocked waiting, so a frame left in a buffer is a hang.
fn emit(frame: &Value) {
    let mut stdout = std::io::stdout();
    writeln!(stdout, "{frame}").expect("write frame");
    stdout.flush().expect("flush frame");
}
