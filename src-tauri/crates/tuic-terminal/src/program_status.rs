//! Program Status Protocol (OSC 7501) reports, revision 0.4:
//! <https://www.superlogical.com/rex/docs/build/program-status>.
//!
//! A report is reduced to the OSC 7770 `state=` payload, so it enters agent
//! state through the same arm, rank and guards as a TUIC hook marker. The
//! ranking is in `docs/backend/agent-state-detection.md`. The `?` query is
//! answered by the terminal fork and never reaches this module.

const MAX_REPORT: usize = 4096;

/// The OSC 7770 `state=` payload of a root report, or `None` when the report
/// must not change the session: a child record (`id`), an unknown or missing
/// state, or a report over the size limit. A root `clear` removes every record,
/// so nothing is working: it is idle (grok quits mid-turn with only `clear`). `title`, `kind`,
/// `progress` and `app` are not used, so they are not validated.
pub(crate) fn root_state(report: &str) -> Option<&'static str> {
    if report.len() > MAX_REPORT {
        return None;
    }
    if field(report, "id").is_some_and(|id| !id.is_empty()) {
        return None;
    }
    match field(report, "state")? {
        "working" => Some("busy"),
        "blocked" => Some("awaiting"),
        "idle" | "done" | "clear" => Some("idle"),
        "error" => Some("error"),
        _ => None,
    }
}

/// The base64 `msg` of a report that [`root_state`] reads as `error`: the text the
/// program shows for its failed turn. Empty when the report names none.
pub(crate) fn error_message(report: &str) -> &str {
    field(report, "msg").unwrap_or_default()
}

/// A malformed pair is skipped; a repeated key: the last one wins.
fn field<'a>(report: &'a str, key: &str) -> Option<&'a str> {
    report
        .split(':')
        .rev()
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
}

#[cfg(test)]
mod tests {
    use super::root_state;

    // Catches: a report mapped to the wrong TUIC state, or `done` left busy.
    #[test]
    fn maps_each_root_state_to_its_tuic_state() {
        for (report, want) in [
            ("state=working:app=codex", Some("busy")),
            ("state=blocked:kind=permission:app=codex", Some("awaiting")),
            ("state=idle:app=codex", Some("idle")),
            ("state=done:app=codex", Some("idle")),
            ("state=error", Some("error")),
            ("state=clear", Some("idle")),
        ] {
            assert_eq!(root_state(report), want, "{report}");
        }
    }

    // Catches: a report that says nothing about the root turn (a future state,
    // no state, a worker's child record or its clear) moving the session state.
    #[test]
    fn ignores_reports_that_do_not_describe_the_root_turn() {
        for report in [
            "state=clear:id=build",
            "state=paused:app=x",
            "app=codex",
            "state=blocked:id=build/test",
            "state=working:id=worker#1",
        ] {
            assert_eq!(root_state(report), None, "{report}");
        }
    }

    // Catches: one bad pair rejecting the whole report, or the first of a
    // repeated key winning.
    #[test]
    fn skips_malformed_pairs_and_keeps_the_last_repeated_key() {
        assert_eq!(
            root_state(" state = idle : junk : Key=x : app=a b : state=working "),
            Some("busy")
        );
    }

    // Catches: a report over the size limit still being applied.
    #[test]
    fn discards_reports_over_the_size_limit() {
        let long = format!("state=working{}", ":x=y".repeat(1100));
        assert_eq!(root_state(&long), None);
    }
}
