//! Regression guard for #181: on Windows every background spawn of a console
//! program must go through the no-window path (`crate::cli::background_command`,
//! `crate::cli::apply_no_window`, or `creation_flags(CREATE_NO_WINDOW)`), or the
//! GUI flashes an empty console window for each one.
//!
//! The test scans every production source file of the app and its crates for
//! `Command::new(` and fails on any site where it cannot prove that this very
//! command gets the flag before it is spawned (see [`protected`]), unless the site
//! appears in [`ALLOWED`]. Test code (`#[cfg(test)]` items, test files) and code
//! whose `#[cfg]` is false on Windows (`unix`, `target_os = "macos"`, ...) are
//! skipped; the `cfg` expression is evaluated, so `not(target_os = "macos")` is
//! scanned.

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
        ]
    );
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
/// - its own builder chain sets `.creation_flags(` before `.spawn(`, `.output(`
///   or `.status(`;
/// - it is bound by `let [mut] NAME = …Command::new(…);` and a later statement in
///   the same block calls `apply_no_window(&mut NAME)`,
///   `apply_no_window(NAME.as_std_mut())` or `NAME.creation_flags(` before NAME is
///   spawned or handed to any other call.
///
/// Anything else (returned, passed along, built in a branch) is unproven and
/// needs an [`ALLOWED`] entry.
fn protected(raw: &[&str], code: &[String], line: usize) -> bool {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let (end, statement) = statement_at(code, line);
    let chain = &statement[statement.find("Command::new(").unwrap_or(0)..];
    let flag = chain.find(".creation_flags(");
    if let Some(spawn) = SPAWNS.iter().filter_map(|s| chain.find(s)).min() {
        return flag.is_some_and(|flag| flag < spawn);
    }
    if flag.is_some() {
        return true;
    }
    let Some(name) = command_binding(&code[line]) else {
        return false;
    };
    let applied = [
        format!("apply_no_window(&mut {name})"),
        format!("apply_no_window({name}.as_std_mut())"),
        format!("{name}.creation_flags("),
    ];
    let base = indent(raw[line]);
    let mut k = end + 1;
    while k < code.len() {
        if indent(raw[k]) < base && code[k].trim_start().starts_with('}') {
            return false; // the block that owns NAME ended
        }
        let (stmt_end, stmt) = statement_at(code, k);
        let stmt: String = stmt.split_whitespace().collect::<Vec<_>>().join(" ");
        if applied.iter().any(|a| stmt.contains(a.as_str())) {
            return true;
        }
        if escapes(&stmt, &name) {
            return false;
        }
        k = stmt_end + 1;
    }
    false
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
