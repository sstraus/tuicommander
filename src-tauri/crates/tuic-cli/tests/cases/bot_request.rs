#![cfg(unix)]
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;

// Catches a missing CLI request reader, changed request identity, or a refusal reported as success.
#[test]
fn bot_request_cli_reads_receipts_and_reports_refusals() {
    for (status, reply, expected_stdout, expected_stderr) in [
        (
            200,
            r#"{"reference":{"source":"request","id":"R-12"},"text":"Inspect the current request"}"#,
            "{\"reference\":{\"source\":\"request\",\"id\":\"R-12\"},\"text\":\"Inspect the current request\"}\n",
            "",
        ),
        (
            404,
            r#"{"error":"Bot not found"}"#,
            "",
            "tuic: Bot request failed (HTTP 404): {\"error\":\"Bot not found\"}\n",
        ),
    ] {
        let root = tuic_test_support::socket_dir();
        let socket = root.path().join("request.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let request_line = line.clone();
            let mut length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse::<usize>().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
            stream.flush().unwrap();
            (
                request_line,
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            )
        });
        let output = tuic_ipc::process::background_command(env!("CARGO_BIN_EXE_tuic"))
            .args(["request", "R-12"])
            .env("TUIC_SOCKET", &socket)
            .output()
            .unwrap();
        let (request, body) = server.join().unwrap();
        assert_eq!(request, "POST /bots/requests HTTP/1.1\r\n");
        assert_eq!(body, serde_json::json!({"action":"get","id":"R-12"}));
        assert_eq!(output.status.success(), status == 200);
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected_stdout);
        assert_eq!(String::from_utf8_lossy(&output.stderr), expected_stderr);
    }
}
