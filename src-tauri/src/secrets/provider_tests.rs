//! Fake-op tests: no test calls the real 1Password CLI.
use super::provider::*;
use super::provider_op::*;
use std::time::Duration;

const FAKE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/secrets/fixtures/fake-op.sh"
);
const VALUE: &str = "s3cr3t-value-2914";

fn op(timeout_ms: u64) -> OpProvider<CommandOpRunner> {
    OpProvider(CommandOpRunner::new(
        "sh",
        &[FAKE],
        Duration::from_millis(timeout_ms),
    ))
}
fn op_ref(item: &str) -> SecretRef {
    SecretRef::Op {
        reference: format!("op://v/i/{item}"),
        account: None,
    }
}

#[test]
fn op_success_returns_value_without_newline() {
    // catches: a trailing newline from `op read` ending up in the secret
    assert_eq!(&*op(5000).resolve(&op_ref("ok")).unwrap(), VALUE);
}

#[test]
fn op_failures_are_typed_and_never_fall_back() {
    // catches: a failed op read stored or substituted as a plain value
    let p = op(5000);
    for (item, want) in [
        ("missing", ProviderError::UnknownReference),
        ("signedout", ProviderError::NotSignedIn),
        ("locked", ProviderError::Locked),
        ("empty", ProviderError::Invalid),
        ("weird", ProviderError::Failed),
    ] {
        assert_eq!(p.resolve(&op_ref(item)).unwrap_err(), want, "{item}");
    }
}

#[test]
fn op_binary_missing_is_op_missing() {
    // catches: a missing CLI reported as a generic failure
    let p = OpProvider(CommandOpRunner::new(
        "/nonexistent/op",
        &[],
        Duration::from_secs(1),
    ));
    assert_eq!(
        p.resolve(&op_ref("ok")).unwrap_err(),
        ProviderError::OpMissing
    );
}

#[test]
fn op_unanswered_prompt_times_out_and_kills_the_child() {
    // catches: a user-away biometric prompt hanging the spawn forever
    let started = std::time::Instant::now();
    assert_eq!(
        op(300).resolve(&op_ref("hang")).unwrap_err(),
        ProviderError::Timeout
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn op_exit_is_not_held_open_by_a_background_helper() {
    // catches: `op` leaving a daemon that inherits stdout, so the pipe read after
    // exit blocks past the timeout and the secret call hangs
    let started = std::time::Instant::now();
    let _ = op(500).resolve(&op_ref("daemon"));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "resolve took {:?} for a 500ms timeout",
        started.elapsed()
    );
}

#[test]
fn op_rejects_flag_like_input_before_spawning() {
    // catches: a saved account or reference smuggling a CLI flag
    let p = op(5000);
    let bad_account = SecretRef::Op {
        reference: "op://v/i/ok".into(),
        account: Some("--config=/tmp/x".into()),
    };
    let bad_ref = SecretRef::Op {
        reference: "--help".into(),
        account: None,
    };
    assert_eq!(p.resolve(&bad_account).unwrap_err(), ProviderError::Invalid);
    assert_eq!(p.resolve(&bad_ref).unwrap_err(), ProviderError::Invalid);
    let good = SecretRef::Op {
        reference: "op://v/i/args".into(),
        account: Some("my.team@example.com".into()),
    };
    assert_eq!(
        &*p.resolve(&good).unwrap(),
        "read --no-newline --account my.team@example.com op://v/i/args"
    );
}
