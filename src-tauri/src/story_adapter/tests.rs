//! Conformance of `ExternalBackend` against real adapter processes: the
//! reference adapter in `scripts/story-adapter-reference/` and small Node
//! scripts that crash or hang.

use super::*;
use std::time::Instant;
use tempfile::TempDir;

fn scratch() -> TempDir {
    TempDir::new_in(crate::test_support::test_temp_root()).unwrap()
}

fn node_script(source: &str, args: &[&str]) -> AdapterCommand {
    let mut all = vec!["-e".to_string(), source.to_string()];
    all.extend(args.iter().map(|arg| arg.to_string()));
    AdapterCommand {
        program: "node".into(),
        args: all,
    }
}

#[test]
fn crashing_adapter_is_unavailable_and_restarts_with_backoff() {
    // Catches: a crash loop that starts a new process on every call, or a
    // failure reported as anything but Unavailable.
    let dir = scratch();
    let spawns = dir.path().join("spawns");
    let backend = ExternalBackend::new(
        node_script(
            "require('fs').appendFileSync(process.argv[1], 'x'); process.exit(3)",
            &[spawns.to_str().unwrap()],
        ),
        dir.path(),
    );
    for _ in 0..4 {
        let result = backend.list_plans();
        assert!(
            matches!(result, Err(AdapterError::Unavailable(_))),
            "{result:?}"
        );
    }
    // First failure restarts at once; the second waits 1 s, so calls 3 and 4 do not spawn.
    assert_eq!(std::fs::read_to_string(&spawns).unwrap(), "xx");
}

#[test]
fn silent_adapter_times_out_as_unavailable() {
    // Catches: an adapter that never answers blocks the caller forever.
    let dir = scratch();
    let backend = ExternalBackend::new(node_script("setInterval(() => {}, 1000)", &[]), dir.path())
        .with_timeout(Duration::from_millis(300));
    let started = Instant::now();
    let result = backend.info();
    assert!(
        matches!(result, Err(AdapterError::Unavailable(_))),
        "{result:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "harness bound: the 300 ms request timeout did not fire"
    );
}

#[test]
fn adapter_with_another_protocol_version_is_refused() {
    // Catches: TUIC accepting an adapter that speaks a different protocol and
    // misreading its answers.
    let dir = scratch();
    let source = r#"
require('readline').createInterface({ input: process.stdin }).on('line', (line) => {
  const { id } = JSON.parse(line);
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result: {
    protocol: 2, adapter: { id: 'future', version: '9' }, capabilities: {} } }) + '\n');
});"#;
    let backend = ExternalBackend::new(node_script(source, &[]), dir.path());
    let result = backend.info();
    assert!(
        matches!(&result, Err(AdapterError::Unavailable(reason)) if reason.contains("protocol 2")),
        "{result:?}"
    );
}

#[test]
fn backoff_doubles_from_one_second_to_sixty() {
    // Catches: an off-by-one that delays the first restart, or an uncapped
    // shift that waits for hours.
    let waits: Vec<u64> = (1..=10).map(|n| backoff(n).as_secs()).collect();
    assert_eq!(waits, vec![0, 1, 2, 4, 8, 16, 32, 60, 60, 60]);
}
