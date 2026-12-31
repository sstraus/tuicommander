//! Rows with which an agent CLI reports that its login is unavailable.

/// True when the current screen of `agent` ends with its own login refusal.
///
/// Every row was recorded from the named CLI (`login-refused-3780.md`). The
/// match needs the native column and prefix, because a healthy turn can print
/// the same words. Claude is absent on purpose: its `StopFailure` hook carries
/// the native error kind.
pub(crate) fn shows_login_refusal(agent: &str, screen: &[String]) -> bool {
    // ego echoes a prompt as `> text`, which the shared cutoff takes for the
    // input box once ego has exited. Its live input box is a bare `>`.
    let input_box = if agent == "ego" {
        screen.iter().rposition(|row| row.trim_end() == ">")
    } else {
        crate::chrome::find_chrome_cutoff(screen)
    };
    let content = &screen[..input_box.unwrap_or(screen.len())];
    let position = |prefix: &str| content.iter().rposition(|row| row.starts_with(prefix));
    // A later prompt or answer row means that the refused turn is history.
    let last_turn = |prefix: &str, later: &[&str]| {
        position(prefix).is_some_and(|at| {
            !content[at + 1..]
                .iter()
                .any(|row| later.iter().any(|mark| row.starts_with(mark)))
        })
    };
    match agent {
        "codex" => {
            (position("  Welcome to Codex, OpenAI's command-line coding agent").is_some()
                && position("  Choose how you want to use Codex.").is_some())
                || last_turn("■ unexpected status 401 Unauthorized", &["› ", "• "])
        }
        "ego" => {
            last_turn("εgo: not signed in to the subscription;", &["> "])
                || last_turn("εgo: the provider returned HTTP 401:", &["> "])
        }
        _ => false,
    }
}
