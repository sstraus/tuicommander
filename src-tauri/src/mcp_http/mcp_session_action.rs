//! Typed native session action input.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
#[allow(
    dead_code,
    reason = "Some existing service adapters retain the original wire object"
)]
pub(super) enum SessionAction {
    List {
        /// Configured remote connection qualifier (session list/output/submit; agent list_peers/send). Remote addresses also accept connection/id; local/id addresses the desktop hub.
        connection_id: Option<String>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: Option<String>,
        /// Inventory only: identity, state, activity_age_ms and explicit omitted_fields.
        compact: Option<bool>,
        /// Opt into byte-bounded JSON-text chunks (inbox/output). Bound includes compact JSON page envelope, excludes MCP framing. Default on continuation: 4096.
        #[schemars(range(min = 1024, max = 65536))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        byte_budget: Option<u64>,
        /// Opaque token from a byte-budget page; repeat with same action and target. Concatenate chunk values then parse JSON. Expires after 300s or cache eviction.
        continuation: Option<String>,
    },
    Create {
        /// Terminal rows (action=create or resize)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        rows: Option<u64>,
        /// Terminal cols (action=create or resize)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        cols: Option<u64>,
        /// Shell binary path (action=create)
        shell: Option<String>,
        /// Working directory (action=create)
        cwd: Option<String>,
    },
    Submit {
        /// Short orchestrator-supplied description shown above the PTY (action=submit or input)
        #[schemars(extend("type" = ["string", "null"]))]
        pty_description: Option<String>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
        /// Non-empty command (action=submit) or raw text (action=input)
        input: String,
        /// action=submit: acknowledgement wait, clamped 250-10000ms, default 3000. action=wait: max wait, default 60000; values at or above 300000 run as 295000.
        #[schemars(range(min = 1, max = 300000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        timeout_ms: Option<u64>,
    },
    ForceRetry {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    #[schemars(extend("anyOf" = [{"required":["input"]},{"required":["special_key"]},{"required":["pty_description"]}]))]
    Input {
        /// Non-empty command (action=submit) or raw text (action=input)
        input: Option<String>,
        /// Special key: enter, tab, ctrl+c, ctrl+d, ctrl+z, ctrl+l, ctrl+a, ctrl+e, ctrl+k, ctrl+u, ctrl+w, ctrl+r, up, down, left, right, home, end, backspace, delete, escape (action=input)
        special_key: Option<String>,
        /// Skip secret-shaped masking only where the owner allowed literal reads for this terminal in TUIC; otherwise ignored. Registered secrets stay masked; the response reports literal (action=output)
        literal: Option<bool>,
        /// Short orchestrator-supplied description shown above the PTY (action=submit or input)
        #[schemars(extend("type" = ["string", "null"]))]
        pty_description: Option<String>,
        /// action=input, shells only: after typing, wait until the terminal stops printing (or this many ms pass) and return the text it printed after the write as `output`, with `settled` and `truncated` (64 KiB). Saves a separate wait and output read.
        #[schemars(range(min = 1, max = 30000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        wait_ms: Option<u64>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Output {
        /// Max scrollback rows (raw: source bytes), default 50. Logical lines and UTF-8 codepoints stay whole, so pages can exceed this limit (action=output)
        #[schemars(with = "Option<i64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
        /// Absolute source-byte offset for format=raw. Use oldest_offset to start, then next_cursor to continue retained output without rerunning a command (action=output)
        #[schemars(range(min = 0))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        from_byte: Option<u64>,
        /// Absolute line number to start reading from. Use oldest_offset from a previous response to read from the beginning of the buffer. Omit to read the tail (action=output)
        #[schemars(with = "Option<i64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        from_line: Option<u64>,
        /// Output format: ANSI escape codes are stripped by default; pass 'raw' to preserve them (action=output)
        format: Option<String>,
        /// Skip secret-shaped masking only where the owner allowed literal reads for this terminal in TUIC; otherwise ignored. Registered secrets stay masked; the response reports literal (action=output)
        literal: Option<bool>,
        /// Cursor from a previous output response (raw: source bytes; text: scrollback rows). Returns a bounded forward page; follow next_cursor while has_more. Omit for snapshot (action=output)
        #[schemars(with = "Option<i64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        since_cursor: Option<u64>,
        /// Configured remote connection qualifier (session list/output/submit; agent list_peers/send). Remote addresses also accept connection/id; local/id addresses the desktop hub.
        connection_id: Option<String>,
        /// Opt into byte-bounded JSON-text chunks (inbox/output). Bound includes compact JSON page envelope, excludes MCP framing. Default on continuation: 4096.
        #[schemars(range(min = 1024, max = 65536))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        byte_budget: Option<u64>,
        /// Opaque token from a byte-budget page; repeat with same action and target. Concatenate chunk values then parse JSON. Expires after 300s or cache eviction.
        continuation: Option<String>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Resize {
        /// Terminal rows (action=create or resize)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        rows: Option<u64>,
        /// Terminal cols (action=create or resize)
        #[schemars(range(min = 1, max = 500))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        cols: Option<u64>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Rename {
        /// action=rename, default true. true protects the name from later OSC/intent title updates; false lets them refine it.
        is_custom: Option<bool>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
        /// New tab display name, non-empty (action=rename, required)
        name: String,
    },
    KeepOpen {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
        /// Required for action=keep_open: true disables idle close for a managed child; false restores it.
        enabled: bool,
    },
    Suspend {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Close {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Kill {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Pause {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Resume {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Status {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    Wait {
        /// Wait target: 'idle' or 'exited' (action=wait, default idle)
        until: Option<String>,
        /// action=submit: acknowledgement wait, clamped 250-10000ms, default 3000. action=wait: max wait, default 60000; values at or above 300000 run as 295000.
        #[schemars(range(min = 1, max = 300000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "super::mcp_input_contract::legacy_optional_u64"
        )]
        timeout_ms: Option<u64>,
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: String,
    },
    DeclareWorktree {
        /// Session address — PTY id, tuic_session, alias, unique short PTY-id prefix, or unique display name. Ambiguous prefixes or names return an error. Required for submit, force_retry, input, output, status, resize, rename, keep_open, suspend, close, kill, pause, resume, wait
        session_id: Option<String>,
        /// Absolute existing linked worktree path (action=declare_worktree, required). Caller only; omit session_id.
        worktree_path: String,
    },
    Help {},
}

#[cfg(test)]
#[test]
fn migrated_native_compatibility_integer_spelling_preserves_fallbacks_and_unsigned_width() {
    use serde_json::{Value, from_str};

    let create: Value = from_str(r#"{"action":"create","rows":24.0,"cols":8e1}"#).unwrap();
    let SessionAction::Create { rows, cols, .. } = SessionAction::deserialize(&create).unwrap()
    else {
        panic!("expected create action");
    };
    assert_eq!((rows, cols), (None, None), "legacy PTY defaults must apply");

    let output: Value =
        from_str(r#"{"action":"output","session_id":"live","since_cursor":18446744073709551615}"#)
            .unwrap();
    let SessionAction::Output { since_cursor, .. } = SessionAction::deserialize(&output).unwrap()
    else {
        panic!("expected output action");
    };
    assert_eq!(since_cursor, Some(u64::MAX));
}
