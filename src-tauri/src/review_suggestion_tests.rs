use super::*;
use std::fmt::Write as _;

const HUNK: &str = "@@ -84,4 +84,4 @@ impl Session {\n     pub fn open() {\n-        let tx = begin().unwrap();\n+        let tx = begin(handle).unwrap();\n         tx";

fn edit(root: &Path, replacement: &str) -> SuggestionEdit {
    SuggestionEdit {
        root: root.to_string_lossy().into_owned(),
        path: "src/session.rs".into(),
        start_line: 85,
        end_line: 85,
        diff_hunk: Some(HUNK.into()),
        expected: None,
        replacement: replacement.into(),
    }
}

fn checkout(line_85: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let mut text = String::new();
    for n in 1..=84 {
        write!(text, "line {n}\r\n").unwrap();
    }
    text.push_str(line_85);
    text.push_str("\r\n        tx\r\n}");
    std::fs::write(dir.path().join("src/session.rs"), text).unwrap();
    dir
}

// Catches: a suggestion written over lines that changed after the review
// (the guard is the only thing between bot text and the user's newer code).
#[test]
fn refuses_when_the_target_lines_no_longer_match_the_hunk() {
    let dir = checkout("        let tx = begin(handle)?;");
    let before = std::fs::read_to_string(dir.path().join("src/session.rs")).unwrap();
    let err = apply_suggestion(edit(
        dir.path(),
        "        let tx = begin(handle).map_err(E::Tx)?;",
    ))
    .unwrap_err();
    assert!(err.contains("changed since the review"), "{err}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/session.rs")).unwrap(),
        before
    );
}

// Catches: CRLF files rewritten with LF, a lost final-newline state, or an undo
// that does not restore the exact bytes.
#[test]
fn applies_then_undoes_to_the_original_bytes() {
    let dir = checkout("        let tx = begin(handle).unwrap();");
    let file = dir.path().join("src/session.rs");
    let before = std::fs::read_to_string(&file).unwrap();
    let applied = apply_suggestion(edit(
        dir.path(),
        "        let tx = begin(handle)\n            .map_err(E::Tx)?;\n",
    ))
    .unwrap();
    assert_eq!((applied.start_line, applied.end_line), (85, 86));
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(after.contains("line 84\r\n        let tx = begin(handle)\r\n            .map_err(E::Tx)?;\r\n        tx\r\n}"));
    let undo = SuggestionEdit {
        start_line: applied.start_line,
        end_line: applied.end_line,
        diff_hunk: None,
        expected: Some(applied.applied.clone()),
        replacement: applied.previous.join("\n"),
        ..edit(dir.path(), "")
    };
    apply_suggestion(undo).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

// Catches: a review path from GitHub escaping the checkout.
#[test]
fn refuses_paths_that_leave_the_checkout() {
    let dir = checkout("x");
    for path in ["../outside.rs", "/etc/passwd", "src\\..\\..\\x", "C:\\x"] {
        let mut e = edit(dir.path(), "y");
        e.path = path.into();
        assert!(
            apply_suggestion(e)
                .unwrap_err()
                .contains("Refused review path"),
            "{path}"
        );
    }
}

// Catches: a hunk that does not reach the target range treated as "no lines expected".
#[test]
fn hunk_lines_refuses_a_range_outside_the_hunk() {
    assert_eq!(
        hunk_lines(HUNK, 85, 85).unwrap(),
        vec!["        let tx = begin(handle).unwrap();"]
    );
    assert!(hunk_lines(HUNK, 90, 91).is_err());
}
