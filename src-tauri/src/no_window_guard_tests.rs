//! Regression guard for #181: on Windows every background spawn of a console
//! program must go through the no-window path (`crate::cli::background_command`,
//! `crate::cli::apply_no_window`, or `creation_flags(CREATE_NO_WINDOW)`), or the
//! GUI flashes an empty console window for each one.
//!
//! The test scans every production source file of the app and its crates for
//! `Command::new(` and fails on any site that neither sets the flag within a few
//! lines nor appears in [`ALLOWED`]. Test code (`#[cfg(test)]` items, test files)
//! and code compiled only off Windows (`#[cfg(unix)]`, `target_os = "macos"`, ...)
//! are skipped.

use std::path::{Path, PathBuf};

/// Lines after a `Command::new(` in which the no-window call must appear.
const WINDOW: usize = 25;
const NO_WINDOW_CALLS: [&str; 3] = ["background_command(", "apply_no_window(", "creation_flags("];

/// Source trees whose spawns are out of scope, with the reason.
const ALLOWED_TREES: &[(&str, &str)] = &[
    (
        "crates/tuic-cli/",
        "console binary run from a terminal: its children share that console",
    ),
    (
        "src/design_mode/demo.rs",
        "test-only module, declared #[cfg(all(test, unix))] in design_mode/mod.rs",
    ),
];

/// Individual production spawns that intentionally skip the no-window path:
/// (file, text of the spawning line, reason). Every entry must still match.
const ALLOWED: &[(&str, &str, &str)] = &[
    // Visible apps the user asked to open: a window is the point.
    (
        "src/agent.rs",
        "Command::new(&resolved)",
        "opens the user's editor or IDE",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"zed\"))",
        "opens the user's editor",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"nvim\"))",
        "opens the user's editor",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"smerge\"))",
        "opens Sublime Merge",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"kitty\"))",
        "opens a terminal window",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"wezterm\"))",
        "opens a terminal window",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(\"alacritty\"))",
        "opens a terminal window",
    ),
    (
        "src/agent.rs",
        "Command::new(\"open\")",
        "macOS app launch via `open`",
    ),
    (
        "src/agent.rs",
        "Command::new(&editor)",
        "opens the user's editor",
    ),
    (
        "src/agent.rs",
        "Command::new(\"wt\")",
        "opens Windows Terminal",
    ),
    (
        "src/agent.rs",
        "Command::new(\"cmd\")",
        "opens a cmd.exe window on purpose",
    ),
    (
        "src/agent.rs",
        "Command::new(\"explorer\")",
        "opens File Explorer",
    ),
    (
        "src/agent.rs",
        "Command::new(&exe)",
        "opens a Git GUI client",
    ),
    (
        "src/agent.rs",
        "Command::new(resolve_cli(&executable))",
        "user-configured custom launcher",
    ),
    (
        "src/design_mode/launcher.rs",
        "std::process::Command::new(executable)",
        "opens the browser for Design Mode",
    ),
    // The flag is applied, just further away than WINDOW.
    (
        "src/agent.rs",
        "Command::new(crate::fs::system32_exe(\"cmd.exe\"))",
        "agent_probe_command: every caller applies apply_no_window",
    ),
    (
        "src/agent.rs",
        "Command::new(path)",
        "agent_probe_command: every caller applies apply_no_window",
    ),
    (
        "src/provider_quota/ego.rs",
        "std::process::Command::new(program)",
        "read_auth_json applies apply_no_window before spawning",
    ),
    (
        "src/secrets/run.rs",
        "tokio::process::Command::new(&argv[0])",
        "creation_flags(CREATE_NO_WINDOW) is set just before spawn",
    ),
    // Children of a process that already has a (hidden) console.
    (
        "crates/tuic-bridge/src/native.rs",
        "std::process::Command::new(\"reg\")",
        "runs inside tuic-bridge, which the app spawns with no window; reg inherits it",
    ),
    (
        "src/lib.rs",
        "std::process::Command::new(executable)",
        "re-launches this same process after an update, keeping its console mode",
    ),
];

#[test]
fn production_spawns_use_no_window_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs(&root.join("src"), &mut files);
    for entry in std::fs::read_dir(root.join("crates")).expect("read crates/") {
        let dir = entry.expect("crate dir").path();
        if dir
            .file_name()
            .is_some_and(|name| name != "tuic-test-support")
        {
            collect_rs(&dir.join("src"), &mut files);
        }
    }
    files.sort();
    assert!(files.len() > 100, "scanned too few files: {}", files.len());

    let mut used = vec![false; ALLOWED.len()];
    let mut missing = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if is_test_file(&rel) || ALLOWED_TREES.iter().any(|(tree, _)| rel.starts_with(tree)) {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {rel}: {e}"));
        let raw: Vec<&str> = source.lines().collect();
        let code = code_lines(&source);
        for line in production_lines(&raw, &code) {
            if !code[line].contains("Command::new(") {
                continue;
            }
            let end = (line + WINDOW).min(raw.len());
            if raw[line..end]
                .iter()
                .any(|l| NO_WINDOW_CALLS.iter().any(|call| l.contains(call)))
            {
                continue;
            }
            let allowed = ALLOWED
                .iter()
                .position(|(file, text, _)| *file == rel && raw[line].contains(text));
            match allowed {
                Some(index) => used[index] = true,
                None => missing.push(format!("{rel}:{}: {}", line + 1, raw[line].trim())),
            }
        }
    }

    assert!(
        missing.is_empty(),
        "production spawns without the Windows no-window path (use crate::cli::background_command, \
         or add an ALLOWED entry with the reason):\n  {}",
        missing.join("\n  ")
    );
    let stale: Vec<_> = ALLOWED
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|((file, text, _), _)| format!("{file}: {text}"))
        .collect();
    assert!(
        stale.is_empty(),
        "ALLOWED entries that match nothing:\n  {}",
        stale.join("\n  ")
    );
}

/// tuic-ipc has no tuic-core dependency, so it sets the flag inline: check it is
/// applied to the command, not merely declared.
#[test]
fn review_agents_applies_create_no_window() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/tuic-ipc/src/review_agents.rs");
    let source = std::fs::read_to_string(path).expect("read review_agents.rs");
    let production = source.split("\nmod tests").next().unwrap_or(&source);
    assert!(
        production.contains("cmd.creation_flags(CREATE_NO_WINDOW);"),
        "crates/tuic-ipc/src/review_agents.rs must apply CREATE_NO_WINDOW to its git command on Windows"
    );
}

#[test]
fn scanner_skips_test_and_non_windows_code() {
    let source = r##"
fn spawn() {
    let _ = Command::new("git");
}
#[cfg(test)]
mod tests {
    const SCRIPT: &str = r#"
}
"#;
    fn helper() { Command::new("git"); }
}
#[cfg(target_os = "macos")]
fn mac() {
    Command::new("open");
}
#[cfg(windows)]
fn win() {
    Command::new("reg");
}
// Command::new("comment")
const S: &str = "Command::new(";
"##;
    let raw: Vec<&str> = source.lines().collect();
    let code = code_lines(source);
    let hits: Vec<usize> = production_lines(&raw, &code)
        .into_iter()
        .filter(|&line| code[line].contains("Command::new("))
        .collect();
    assert_eq!(hits, vec![2, 17], "{hits:?}");
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_file(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.ends_with("_tests.rs")
        || name == "tests.rs"
        || name.contains("fixture")
        || rel.contains("/tests/")
        || rel.contains("test_support")
        || rel.contains("test_fixtures")
}

/// The source with comments, string and char literals blanked out, one entry per line.
fn code_lines(source: &str) -> Vec<String> {
    enum State {
        Code,
        LineComment,
        BlockComment(usize),
        Str,
        RawStr(usize),
    }
    let chars: Vec<char> = source.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(source.len());
    let mut state = State::Code;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            if matches!(state, State::LineComment) {
                state = State::Code;
            }
            out.push('\n');
            i += 1;
            continue;
        }
        match state {
            State::Code => {
                let next = chars.get(i + 1).copied();
                let prev = i.checked_sub(1).map(|p| chars[p]);
                if c == '/' && next == Some('/') {
                    state = State::LineComment;
                } else if c == '/' && next == Some('*') {
                    state = State::BlockComment(1);
                    out.push(' ');
                    i += 1;
                } else if c == '"' {
                    state = State::Str;
                } else if c == 'r'
                    && (prev.is_none_or(|p| !ident(p))
                        || (prev == Some('b') && i.checked_sub(2).is_none_or(|p| !ident(chars[p]))))
                {
                    let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
                    if chars.get(i + 1 + hashes) == Some(&'"') {
                        state = State::RawStr(hashes);
                        out.push_str(&" ".repeat(hashes + 1));
                        i += hashes + 1;
                    } else {
                        out.push(c);
                        i += 1;
                        continue;
                    }
                } else if c == '\'' {
                    // A char literal ('x', '\n', '\u{..}'); otherwise a lifetime.
                    let len = if next == Some('\\') {
                        chars[i + 3..]
                            .iter()
                            .position(|&q| q == '\'')
                            .map(|p| p + 4)
                    } else if chars.get(i + 2) == Some(&'\'') {
                        Some(3)
                    } else {
                        None
                    };
                    if let Some(len) = len {
                        out.push_str(&" ".repeat(len));
                        i += len;
                        continue;
                    }
                    out.push(c);
                    i += 1;
                    continue;
                } else {
                    out.push(c);
                    i += 1;
                    continue;
                }
                out.push(' ');
            }
            State::LineComment => out.push(' '),
            State::BlockComment(depth) => {
                let next = chars.get(i + 1).copied();
                if c == '*' && next == Some('/') {
                    state = if depth == 1 {
                        State::Code
                    } else {
                        State::BlockComment(depth - 1)
                    };
                    out.push(' ');
                    i += 1;
                } else if c == '/' && next == Some('*') {
                    state = State::BlockComment(depth + 1);
                    out.push(' ');
                    i += 1;
                }
                out.push(' ');
            }
            State::Str => {
                if c == '\\' {
                    out.push(' ');
                    i += 1;
                    if chars.get(i) == Some(&'\n') {
                        continue;
                    }
                } else if c == '"' {
                    state = State::Code;
                }
                out.push(' ');
            }
            State::RawStr(hashes) => {
                if c == '"'
                    && chars[i + 1..]
                        .iter()
                        .take(hashes)
                        .filter(|&&h| h == '#')
                        .count()
                        == hashes
                {
                    state = State::Code;
                    out.push_str(&" ".repeat(hashes));
                    i += hashes;
                }
                out.push(' ');
            }
        }
        i += 1;
    }
    // `lines()` on both sides keeps the indices aligned with `source.lines()`.
    out.lines().map(str::to_owned).collect()
}

/// Indices of the lines that are compiled into a Windows production build:
/// everything except items under a test-only or non-Windows `#[cfg]`.
fn production_lines(raw: &[&str], code: &[String]) -> Vec<usize> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut kept = Vec::new();
    let mut i = 0;
    while i < code.len() {
        let attr = code[i].trim();
        if attr.starts_with("#![cfg(") && excludes_windows_build(raw[i].trim()) {
            return Vec::new(); // the whole file is test-only or off Windows
        }
        if !(attr.starts_with("#[cfg(") && excludes_windows_build(raw[i].trim())) {
            kept.push(i);
            i += 1;
            continue;
        }
        // Skip further attributes, then the item they apply to.
        let mut j = i + 1;
        while j < code.len() && code[j].trim().starts_with("#[") {
            j += 1;
        }
        let item_indent = indent(raw[j.min(raw.len() - 1)]);
        let mut depth: i64 = 0;
        let mut end = code.len() - 1;
        let mut k = j;
        while k < code.len() {
            let line = code[k].trim_end();
            if depth == 0 && line.ends_with('{') && indent(raw[k]) == item_indent {
                // rustfmt closes a block at the indentation it opened at.
                let close = (k + 1..code.len())
                    .find(|&m| indent(raw[m]) == item_indent && code[m].trim().starts_with('}'));
                end = close.unwrap_or(code.len() - 1);
                break;
            }
            depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
            if depth <= 0 && (line.ends_with(';') || line.ends_with('}') || line.ends_with(',')) {
                end = k;
                break;
            }
            k += 1;
        }
        i = end + 1;
    }
    kept
}

/// Whether a `#[cfg(...)]` attribute keeps its item out of Windows production builds.
fn excludes_windows_build(attr: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    if words(&attr.replace("not(test)", ""))
        .iter()
        .any(|w| w == "test")
    {
        return true;
    }
    let positive = attr
        .replace("not(windows)", "")
        .replace("not(target_os = \"windows\")", "");
    let windows = words(&positive).iter().any(|w| w == "windows");
    let off_windows = words(attr).iter().any(|w| w == "unix")
        || [
            "\"macos\"",
            "\"linux\"",
            "\"ios\"",
            "\"android\"",
            "\"apple\"",
        ]
        .iter()
        .any(|os| attr.contains(os))
        || attr.contains("not(windows)")
        || attr.contains("not(target_os = \"windows\")");
    off_windows && !windows
}
