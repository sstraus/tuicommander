//! Regression guard for #181: on Windows every background spawn of a console
//! program must go through the no-window path (`crate::cli::background_command`,
//! `crate::cli::apply_no_window`, or `creation_flags(CREATE_NO_WINDOW)`), or the
//! GUI flashes an empty console window for each one.
//!
//! The test scans every production source file of the app and its crates for
//! `Command::new(` and fails on any site where it cannot prove that this very
//! command gets the flag on every Windows build before it is spawned (see
//! [`protected`]), unless the site appears in [`ALLOWED`]. Test code
//! (`#[cfg(test)]` items, test files) and code whose `#[cfg]` is false on Windows
//! (`unix`, `target_os = "macos"`, ...) are skipped; the `cfg` expression is
//! evaluated, so `not(target_os = "macos")` is scanned.

use std::path::{Path, PathBuf};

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
        "Command::new(cli_name)",
        "editor/IDE fallback when its CLI is not on PATH: opens the user's editor or IDE",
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
    // The flag is applied, but somewhere the scanner cannot follow.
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
            if protected(raw.as_slice(), &code, line) {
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
#[cfg(not(target_os = "macos"))]
fn not_mac() {
    Command::new("a");
}
#[cfg(not(unix))]
fn not_unix() {
    Command::new("b");
}
#[cfg(any(test, windows))]
fn test_or_windows() {
    Command::new("c");
}
#[cfg(all(test, windows))]
fn windows_test() {
    Command::new("d");
}
#[cfg(all(
    unix,
    feature = "desktop"
))]
fn unix_desktop() {
    Command::new("e");
}
#[cfg(feature = "desktop")]
fn desktop() {
    Command::new("f");
}
"##;
    let raw: Vec<&str> = source.lines().collect();
    let code = code_lines(source);
    let hits: Vec<&str> = production_lines(&raw, &code)
        .into_iter()
        .filter(|&line| code[line].contains("Command::new("))
        .map(|line| raw[line].trim())
        .collect();
    assert_eq!(
        hits,
        [
            "let _ = Command::new(\"git\");",
            "Command::new(\"reg\");",
            "Command::new(\"a\");",
            "Command::new(\"b\");",
            "Command::new(\"c\");",
            "Command::new(\"f\");",
        ]
    );
}

#[test]
fn cfg_evaluates_for_windows_production() {
    let cases = [
        ("#[cfg(windows)]", Cfg::Yes),
        ("#[cfg(unix)]", Cfg::No),
        ("#[cfg(test)]", Cfg::No),
        ("#[cfg(not(test))]", Cfg::Yes),
        ("#[cfg(target_os = \"macos\")]", Cfg::No),
        ("#[cfg(not(target_os = \"macos\"))]", Cfg::Yes),
        ("#[cfg(not(unix))]", Cfg::Yes),
        ("#[cfg(any(test, windows))]", Cfg::Yes),
        ("#[cfg(all(test, windows))]", Cfg::No),
        (
            "#[cfg(any(target_os = \"macos\", target_os = \"linux\"))]",
            Cfg::No,
        ),
        ("#[cfg(all(unix, not(target_os = \"macos\")))]", Cfg::No),
        ("#[cfg(any(test, feature = \"test-support\"))]", Cfg::No),
        ("#[cfg(feature = \"desktop\")]", Cfg::Maybe),
        ("#[cfg(not(feature = \"desktop\"))]", Cfg::Maybe),
        ("#[cfg(all(windows, feature = \"desktop\"))]", Cfg::Maybe),
        ("#![cfg(unix)]", Cfg::No),
        ("#[cfg(something(odd]", Cfg::Maybe),
    ];
    for (attr, want) in cases {
        assert_eq!(cfg_on_windows(attr), want, "{attr}");
    }
}

#[test]
fn protection_is_tied_to_the_spawned_command() {
    let source = r##"
fn applied_before_spawn() {
    let mut cmd = Command::new("git");
    cmd.arg("x");
    crate::cli::apply_no_window(&mut cmd);
    cmd.output();
}
fn spawned_before_applied() {
    let mut cmd = Command::new("git");
    cmd.output();
    crate::cli::apply_no_window(&mut cmd);
}
fn chain_without_flag() {
    let out = Command::new("git").arg("x").output();
}
fn another_command_is_protected() {
    let mut other = Command::new("git");
    let mut cmd = background_command("git");
    crate::cli::apply_no_window(&mut cmd);
    other.spawn();
}
fn tokio_as_std_mut() {
    let mut command = tokio::process::Command::new("ssh");
    crate::cli::apply_no_window(command.as_std_mut());
}
fn cfg_block_sets_flag() {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}
fn returned() -> Command {
    Command::new("git")
}
fn passed_on_first() {
    let mut cmd = Command::new("git");
    run(&mut cmd);
    crate::cli::apply_no_window(&mut cmd);
}
fn flag_in_own_chain() {
    let _ = Command::new("taskkill").creation_flags(0x0800_0000).status();
}
fn flag_after_spawn_in_chain() {
    let _ = Command::new("taskkill").status().map(|s| s.creation_flags(0));
}
fn block_ends_first() {
    {
        let mut cmd = Command::new("git");
    }
    crate::cli::apply_no_window(&mut cmd);
}
fn chain_flags_zero() {
    let _ = Command::new("git").creation_flags(0).output();
}
fn bound_flags_zero() {
    let mut cmd = Command::new("git");
    cmd.creation_flags(0);
    cmd.output();
}
fn bound_flags_unknown() {
    let mut cmd = Command::new("git");
    cmd.creation_flags(flags);
    cmd.output();
}
fn no_window_and_suspended() {
    let mut cmd = Command::new("git");
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    cmd.output();
}
fn flags_replaced_later() {
    let mut cmd = Command::new("git");
    crate::cli::apply_no_window(&mut cmd);
    cmd.creation_flags(CREATE_SUSPENDED);
    cmd.output();
}
fn flags_replaced_in_chain() {
    let mut cmd = Command::new("git");
    crate::cli::apply_no_window(&mut cmd);
    cmd.arg("x").creation_flags(0).output();
}
fn unix_block_protection() {
    let mut cmd = Command::new("git");
    #[cfg(unix)]
    {
        crate::cli::apply_no_window(&mut cmd);
    }
    cmd.output();
}
fn unix_statement_protection() {
    let mut cmd = Command::new("git");
    #[cfg(unix)]
    crate::cli::apply_no_window(&mut cmd);
    cmd.output();
}
fn feature_protection() {
    let mut cmd = Command::new("git");
    #[cfg(feature = "quiet")]
    crate::cli::apply_no_window(&mut cmd);
    cmd.output();
}
fn conditional_protection() {
    let mut cmd = Command::new("git");
    if quiet {
        crate::cli::apply_no_window(&mut cmd);
    }
    cmd.output();
}
fn windows_statement_protection() {
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(0x08000000);
    cmd.output();
}
fn unix_only_use_is_ignored() {
    let mut cmd = Command::new("git");
    #[cfg(unix)]
    {
        prepare(&mut cmd);
    }
    crate::cli::apply_no_window(&mut cmd);
    cmd.output();
}
"##;
    let raw: Vec<&str> = source.lines().collect();
    let code = code_lines(source);
    let mut verdicts = Vec::new();
    let mut function = "";
    for (line, text) in raw.iter().enumerate() {
        if let Some(name) = text.strip_prefix("fn ") {
            function = name.split('(').next().unwrap();
        }
        if code[line].contains("Command::new(") {
            verdicts.push((function, protected(&raw, &code, line)));
        }
    }
    assert_eq!(
        verdicts,
        [
            ("applied_before_spawn", true),
            ("spawned_before_applied", false),
            ("chain_without_flag", false),
            ("another_command_is_protected", false),
            ("tokio_as_std_mut", true),
            ("cfg_block_sets_flag", true),
            ("returned", false),
            ("passed_on_first", false),
            ("flag_in_own_chain", true),
            ("flag_after_spawn_in_chain", false),
            ("block_ends_first", false),
            ("chain_flags_zero", false),
            ("bound_flags_zero", false),
            ("bound_flags_unknown", false),
            ("no_window_and_suspended", true),
            ("flags_replaced_later", false),
            ("flags_replaced_in_chain", false),
            ("unix_block_protection", false),
            ("unix_statement_protection", false),
            ("feature_protection", false),
            ("conditional_protection", false),
            ("windows_statement_protection", true),
            ("unix_only_use_is_ignored", true),
        ]
    );
}

#[test]
fn creation_flags_must_include_create_no_window() {
    let cases = [
        ("CREATE_NO_WINDOW", true),
        ("CREATE_NO_WINDOW | CREATE_SUSPENDED", true),
        (
            "windows_sys::Win32::System::Threading::CREATE_NO_WINDOW",
            true,
        ),
        ("0x08000000", true),
        ("0x0800_0000", true),
        ("0x0800_0000u32 | DETACHED_PROCESS", true),
        ("134217728", true),
        ("0", false),
        ("CREATE_SUSPENDED", false),
        ("DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP", false),
        ("flags", false),
        ("CREATE_NO_WINDOW & 0", false),
        ("CREATE_NO_WINDOW || x", false),
        ("!CREATE_NO_WINDOW", false),
        ("if quiet { CREATE_NO_WINDOW } else { 0 }", false),
        ("", false),
    ];
    for (flags, want) in cases {
        assert_eq!(sets_no_window(flags), want, "{flags}");
    }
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
/// everything except items whose `#[cfg]` is false on Windows outside tests.
fn production_lines(raw: &[&str], code: &[String]) -> Vec<usize> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut kept = Vec::new();
    let mut i = 0;
    while i < code.len() {
        let line = code[i].trim_start();
        let inner = line.starts_with("#![cfg(");
        if !(inner || line.starts_with("#[cfg(")) {
            kept.push(i);
            i += 1;
            continue;
        }
        let attr_end = attribute_end(code, i);
        let attr: String = raw[i..=attr_end].join(" ");
        if cfg_on_windows(&attr) != Cfg::No {
            kept.extend(i..=attr_end);
            i = attr_end + 1;
            continue;
        }
        if inner {
            return Vec::new(); // the whole file is test-only or off Windows
        }
        // Skip further attributes, then the item they apply to.
        let mut j = attr_end + 1;
        while j < code.len() && code[j].trim_start().starts_with("#[") {
            j = attribute_end(code, j) + 1;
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

/// Last line of the attribute that starts on `start` (rustfmt splits long ones).
fn attribute_end(code: &[String], start: usize) -> usize {
    let mut depth = 0i64;
    for (k, line) in code.iter().enumerate().skip(start) {
        depth += line.matches('[').count() as i64 - line.matches(']').count() as i64;
        if depth <= 0 {
            return k;
        }
    }
    code.len() - 1
}

/// Whether a `#[cfg]` predicate holds in a Windows production build (not a test).
/// `Maybe` for what the build options decide (features other than test-support,
/// target_arch, debug_assertions, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cfg {
    Yes,
    No,
    Maybe,
}

/// Evaluate the `cfg(...)` in an attribute such as `#[cfg(not(target_os = "macos"))]`.
/// Anything that does not parse counts as `Maybe`, so the item stays scanned.
fn cfg_on_windows(attr: &str) -> Cfg {
    #[derive(Debug, PartialEq)]
    enum Token {
        Ident(String),
        Str(String),
        Open,
        Close,
        Comma,
        Eq,
    }
    let Some(open) = attr.find("cfg(") else {
        return Cfg::Maybe;
    };
    let mut tokens = Vec::new();
    let mut chars = attr[open + 3..].chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            ',' => tokens.push(Token::Comma),
            '=' => tokens.push(Token::Eq),
            '"' => {
                let mut value = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    value.push(c);
                }
                tokens.push(Token::Str(value));
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut ident = c.to_string();
                while let Some(&c) = chars.peek() {
                    if !(c.is_alphanumeric() || c == '_') {
                        break;
                    }
                    ident.push(c);
                    chars.next();
                }
                tokens.push(Token::Ident(ident));
            }
            ']' => break,
            _ => {}
        }
    }

    fn predicate(tokens: &[Token], at: &mut usize) -> Option<Cfg> {
        let Token::Ident(name) = tokens.get(*at)? else {
            return None;
        };
        *at += 1;
        match tokens.get(*at) {
            Some(Token::Open) => {
                *at += 1;
                let mut values = Vec::new();
                while tokens.get(*at) != Some(&Token::Close) {
                    values.push(predicate(tokens, at)?);
                    if tokens.get(*at) == Some(&Token::Comma) {
                        *at += 1;
                    }
                }
                *at += 1;
                match name.as_str() {
                    "all" if values.contains(&Cfg::No) => Some(Cfg::No),
                    "all" if values.iter().all(|v| *v == Cfg::Yes) => Some(Cfg::Yes),
                    "any" if values.contains(&Cfg::Yes) => Some(Cfg::Yes),
                    "any" if values.iter().all(|v| *v == Cfg::No) => Some(Cfg::No),
                    "all" | "any" => Some(Cfg::Maybe),
                    "not" if values.len() == 1 => Some(match values[0] {
                        Cfg::Yes => Cfg::No,
                        Cfg::No => Cfg::Yes,
                        Cfg::Maybe => Cfg::Maybe,
                    }),
                    _ => None,
                }
            }
            Some(Token::Eq) => {
                let Token::Str(value) = tokens.get(*at + 1)? else {
                    return None;
                };
                *at += 2;
                let is = |yes: bool| Some(if yes { Cfg::Yes } else { Cfg::No });
                match name.as_str() {
                    "target_os" => is(value == "windows"),
                    "target_family" => is(value == "windows"),
                    "target_vendor" if value == "apple" => Some(Cfg::No),
                    "feature" if value == "test-support" => Some(Cfg::No),
                    _ => Some(Cfg::Maybe),
                }
            }
            _ => Some(match name.as_str() {
                "windows" => Cfg::Yes,
                "unix" | "test" | "miri" | "doc" => Cfg::No,
                _ => Cfg::Maybe,
            }),
        }
    }

    // tokens: Open <predicate> Close
    if tokens.first() != Some(&Token::Open) {
        return Cfg::Maybe;
    }
    let mut at = 1;
    match predicate(&tokens, &mut at) {
        Some(value) if tokens.get(at) == Some(&Token::Close) => value,
        _ => Cfg::Maybe,
    }
}

const SPAWNS: [&str; 3] = [".spawn(", ".output(", ".status("];

/// Whether the command that `Command::new(` on `line` creates gets the no-window
/// flag before it can be spawned. Two shapes are proven:
///
/// - its own builder chain sets `.creation_flags(F)` before `.spawn(`, `.output(`
///   or `.status(`;
/// - it is bound by `let [mut] NAME = …Command::new(…);` and a later statement in
///   the same block calls `apply_no_window(&mut NAME)`,
///   `apply_no_window(NAME.as_std_mut())` or `NAME.creation_flags(F)` before NAME is
///   spawned or handed to any other call. That statement must run on every Windows
///   build: no `#[cfg]` on it that can be false there, and no enclosing block other
///   than a bare `{ }` (an `if`, `match`, loop or closure may not run). Statements
///   compiled out on Windows are ignored.
///
/// `F` must include `CREATE_NO_WINDOW` (see [`sets_no_window`]), and since
/// `creation_flags` replaces the flags, a later call without it undoes the
/// protection. Anything else (returned, passed along, built in a branch, unknown
/// flags) is unproven and needs an [`ALLOWED`] entry.
fn protected(raw: &[&str], code: &[String], line: usize) -> bool {
    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        /// A bare `{ }` that runs whenever the code around it runs.
        Always,
        /// The body of an `if`, `match`, loop, closure, ...: it may not run.
        Branch,
        /// Compiled out on Windows.
        Off,
    }
    let (end, statement) = statement_at(code, line);
    let chain = compact(&statement[statement.find("Command::new(").unwrap_or(0)..]);
    match chain_flags(&chain) {
        Some(sets) => return sets,
        None if SPAWNS.iter().any(|s| chain.contains(s)) => return false,
        None => {}
    }
    let Some(name) = command_binding(&code[line]) else {
        return false;
    };
    let mut blocks: Vec<Block> = Vec::new();
    let mut protected = false;
    let mut k = end + 1;
    while k < code.len() {
        let (stmt_end, stmt) = statement_at(code, k);
        let gate = statement_cfg(raw, code, k, stmt_end);
        let body = strip_attributes(&stmt);
        let live = gate != Cfg::No && !blocks.contains(&Block::Off);
        let always = gate == Cfg::Yes
            && blocks.iter().all(|b| *b == Block::Always)
            && !body.contains(['{', '}']);
        if live {
            match flags_set_on(&compact(body), &name) {
                Some(false) => protected = false,
                Some(true) if always => protected = true,
                _ => {}
            }
            // Applying the flag hands NAME to a call, but it is not a use to stop at:
            // a later `creation_flags` can still replace the flags.
            let stmt = stmt
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace(&format!("apply_no_window(&mut {name})"), "")
                .replace(&format!("apply_no_window({name}.as_std_mut())"), "");
            if escapes(&stmt, &name) {
                return protected;
            }
        }
        for c in body.chars() {
            if c == '}' && blocks.pop().is_none() {
                return protected; // the block that owns NAME ended
            }
            if c == '{' {
                blocks.push(if !live {
                    Block::Off
                } else if gate == Cfg::Yes && body.trim() == "{" {
                    Block::Always
                } else {
                    Block::Branch
                });
            }
        }
        k = stmt_end + 1;
    }
    protected
}

/// The statement text without whitespace (strings and comments are already blank).
fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Whether a compact builder chain sets the flags before it spawns: the last
/// `.creation_flags(F)` ahead of the first spawn decides. `None` if there is none.
fn chain_flags(chain: &str) -> Option<bool> {
    const CALL: &str = ".creation_flags(";
    let stop = SPAWNS
        .iter()
        .filter_map(|s| chain.find(s))
        .min()
        .unwrap_or(chain.len());
    let mut sets = None;
    let mut from = 0;
    while let Some(at) = chain[from..stop].find(CALL) {
        from += at + CALL.len();
        sets = Some(sets_no_window(call_argument(&chain[from..])));
    }
    sets
}

/// The text up to the parenthesis that closes a call whose argument starts `text`.
fn call_argument(text: &str) -> &str {
    let mut depth = 1;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[..i];
                }
            }
            _ => {}
        }
    }
    text
}

/// Whether a `creation_flags` argument provably includes CREATE_NO_WINDOW: an
/// `|` of plain names and integer literals, one of which is `CREATE_NO_WINDOW`
/// (any path) or a literal with bit 0x0800_0000 set. Anything else is unproven.
fn sets_no_window(flags: &str) -> bool {
    let flags = compact(flags);
    let terms: Vec<&str> = flags.split('|').collect();
    let plain = |t: &&str| {
        !t.is_empty()
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
    };
    let literal = |t: &str| -> Option<u64> {
        let digits = t.replace('_', "");
        let digits = ["u32", "u64", "usize", "i32", "i64"]
            .iter()
            .find_map(|s| digits.strip_suffix(s))
            .unwrap_or(&digits);
        match digits.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => digits.parse().ok(),
        }
    };
    terms.iter().all(plain)
        && terms.iter().any(|t| {
            t.rsplit("::").next() == Some("CREATE_NO_WINDOW")
                || literal(t).is_some_and(|v| v & 0x0800_0000 != 0)
        })
}

/// Whether a compact statement sets NAME's creation flags: `Some(true)` if it
/// applies the no-window flag, `Some(false)` if it sets flags without it.
fn flags_set_on(stmt: &str, name: &str) -> Option<bool> {
    if stmt.contains(&format!("apply_no_window(&mut{name})"))
        || stmt.contains(&format!("apply_no_window({name}.as_std_mut())"))
    {
        return Some(true);
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let receiver = format!("{name}.");
    let mut sets = None;
    let mut from = 0;
    while let Some(found) = stmt[from..].find(&receiver) {
        let at = from + found;
        from = at + receiver.len();
        if stmt[..at].chars().next_back().is_some_and(ident) {
            continue;
        }
        match chain_flags(&stmt[at..]) {
            Some(false) => return Some(false),
            Some(true) => sets = Some(true),
            None => {}
        }
    }
    sets
}

/// The `#[cfg]` that gates the statement on lines `start..=end`: `Yes` if it has
/// none, otherwise the conjunction of its `#[cfg(...)]` attributes.
fn statement_cfg(raw: &[&str], code: &[String], start: usize, end: usize) -> Cfg {
    let mut gate = Cfg::Yes;
    let mut j = start;
    while j <= end && code[j].trim().is_empty() {
        j += 1;
    }
    while j <= end && code[j].trim_start().starts_with("#[") {
        let attr_end = attribute_end(code, j);
        if code[j].trim_start().starts_with("#[cfg(") {
            gate = match (gate, cfg_on_windows(&raw[j..=attr_end].join(" "))) {
                (Cfg::No, _) | (_, Cfg::No) => Cfg::No,
                (Cfg::Maybe, _) | (_, Cfg::Maybe) => Cfg::Maybe,
                _ => Cfg::Yes,
            };
        }
        j = attr_end + 1;
    }
    gate
}

/// A statement without its leading `#[...]` attributes.
fn strip_attributes(stmt: &str) -> &str {
    let mut rest = stmt.trim_start();
    while rest.starts_with("#[") {
        let mut depth = 0;
        let mut cut = rest.len();
        for (i, c) in rest.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        cut = i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = rest[cut..].trim_start();
    }
    rest
}

/// The statement starting on `start`, joined into one string, and its last line.
/// A statement ends where brackets balance on a line ending in `;`, `,`, `{` or `}`.
fn statement_at(code: &[String], start: usize) -> (usize, String) {
    let mut depth = 0i64;
    let mut text = String::new();
    for (k, line) in code.iter().enumerate().skip(start) {
        text.push_str(line);
        text.push(' ');
        depth += line.matches(['(', '[']).count() as i64 - line.matches([')', ']']).count() as i64;
        let trimmed = line.trim_end();
        if depth <= 0 && trimmed.ends_with([';', ',', '{', '}']) {
            return (k, text);
        }
    }
    (code.len() - 1, text)
}

/// `NAME` in `let [mut] NAME[: T] = [&mut ]path::Command::new(…`, if the line binds
/// the command itself (not the result of a chain on it).
fn command_binding(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("let ")?;
    let rest = rest.strip_prefix("mut ").unwrap_or(rest);
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let (_, rhs) = rest.split_once('=')?;
    let rhs = rhs.trim_start();
    let rhs = rhs.strip_prefix("&mut ").unwrap_or(rhs);
    let path = &rhs[..rhs.find("Command::new(")?];
    (!name.is_empty()
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == ':'))
    .then_some(name)
}

/// Whether a statement spawns NAME or passes it to a call, so a flag set later
/// would come too late (or could not be checked).
fn escapes(stmt: &str, name: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(found) = stmt[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let before = stmt[..at].chars().next_back();
        let after = stmt[from..].chars().next();
        if before.is_some_and(ident) || after.is_some_and(ident) {
            continue;
        }
        let rest = &stmt[from..];
        if SPAWNS.iter().any(|s| rest.contains(s)) {
            return true;
        }
        let lead = stmt[..at].trim_end();
        if lead.ends_with('(')
            || lead.ends_with(',')
            || lead.ends_with("&mut")
            || lead.ends_with('&')
        {
            return true;
        }
    }
    false
}
