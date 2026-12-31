/// The heading of the reject step, and the placeholder of its empty field.
const REJECT_REASON: &str = "Tell OpenCode what to do differently";
const REJECT_TITLES: [&str; 2] = ["Reject permission", "Reject"];

/// The words of the rows without the layout: OpenCode breaks the row of the options
/// below 80 columns. `█` is the scroll bar at the right edge.
fn words(rows: &[impl AsRef<str>]) -> impl Iterator<Item = &str> {
    rows.iter()
        .flat_map(|row| row.as_ref().split_whitespace())
        .filter(|word| *word != "█")
}

/// The text of an open permission dialog of the OpenCode 2.5.1 mini interface
/// (`opencode-2.5.1-mini-permission-*-3872.*`): a `△ Permission required` row, the
/// request, and the options as the last content, on one row from 80 columns and on two
/// rows below that (recorded at 64, 72, 76, 80, 84, 90 and 100 columns).
///
/// The text has no answer buttons on purpose. The options stand side by side
/// (`⇆ select`), and every `ChoiceSelectionMode` moves with the up and down keys,
/// so a button for `Reject` could confirm `Allow once`.
///
/// At 52 columns and less a compact form takes its place: up to three rows of options,
/// `pgup/pgdn scroll` instead of the key hints and, at 20 columns, a cut title
/// (`opencode-2.5.1-mini-dialog-words-30-columns-3907.*`, seen from 20 to 52 columns).
///
/// DEFERRED (2026-12-28) — less than 20 columns is not recorded. An unread form returns
/// `None` and the session shows no wait, but [`opencode_dialog_owns_keys`] still refuses
/// typed text.
pub fn opencode_permission_text(screen_rows: &[String]) -> Option<String> {
    step_text(
        screen_rows,
        &["Permission required", "Permission"],
        &[
            "Allow once Always allow Reject ⇆ select enter confirm esc reject",
            "Allow once Always allow Reject pgup/pgdn scroll",
        ],
    )
}

/// The text of the open step of an OpenCode permission. `Always allow` and `Reject` open
/// a second step (`opencode-2.5.1-mini-permission-*-step-3897.*`), where Escape goes back
/// to the request, so only [`opencode_permission_text`] tells that Escape opens the reject step.
pub fn opencode_dialog_text(screen_rows: &[String]) -> Option<String> {
    opencode_permission_text(screen_rows)
        .or_else(|| {
            step_text(
                screen_rows,
                &["Always allow"],
                &[
                    "Confirm Cancel ⇆ select enter confirm esc cancel",
                    "Confirm Cancel pgup/pgdn scroll",
                ],
            )
        })
        .or_else(|| {
            // Its input field stands on the row of the key hints from 80 columns, so a
            // typed reason stays out of the text. The first paint of the step keeps the
            // `esc reject` of the request for one record.
            let title = title_row(screen_rows, &REJECT_TITLES)?;
            let below = &screen_rows[title + 1..];
            // The compact form shows the reason only as the placeholder of the field.
            let compact = (0..below.len())
                .rev()
                .any(|start| words(&below[start..]).eq("enter reject esc back".split(' ')));
            let mut step = below
                .iter()
                .map(|row| row.trim())
                .filter(|row| !row.is_empty());
            let asks = step.next() == Some(REJECT_REASON);
            let hints = step.next_back()?;
            (compact
                || asks
                    && ["enter confirm  esc cancel", "enter confirm  esc reject"]
                        .iter()
                        .any(|end| hints.ends_with(end)))
            .then(|| format!("Reject permission\n{REJECT_REASON}"))
        })
}

/// Whether the reject step is open and its field shows only the placeholder. Enter then
/// rejects the request without a reason
/// (`opencode-2.5.1-mini-no-30-columns-3913.tcap`). Everything below the title must
/// match, so a typed reason and a half painted step do not count.
pub fn opencode_reject_step_is_empty(screen_rows: &[String]) -> bool {
    title_row(screen_rows, &REJECT_TITLES).is_some_and(|title| {
        let below = words(&screen_rows[title + 1..])
            .collect::<Vec<_>>()
            .join(" ");
        below == format!("{REJECT_REASON} enter reject esc back")
            || below == format!("{REJECT_REASON} {REJECT_REASON} enter confirm esc cancel")
    })
}

/// `titles` holds the full title first, then the form that a narrow terminal cuts.
fn title_row(screen_rows: &[String], titles: &[&str]) -> Option<usize> {
    screen_rows.iter().rposition(|row| {
        row.trim()
            .strip_prefix("△ ")
            .is_some_and(|title| titles.contains(&title))
    })
}

/// The full title and the rows of a step whose last content is one of `options`.
fn step_text(screen_rows: &[String], titles: &[&str], options: &[&str]) -> Option<String> {
    let first = title_row(screen_rows, titles)?;
    let options = (first + 1..screen_rows.len()).rev().find(|&start| {
        options
            .iter()
            .any(|options| words(&screen_rows[start..]).eq(options.split(' ')))
    })?;
    let title = titles[0];
    let mut text = title.to_owned();
    for row in &screen_rows[first + 1..options] {
        let row = row.trim_end().trim_end_matches('█').trim();
        if !row.is_empty() {
            text.push('\n');
            text.push_str(row);
        }
    }
    (text.len() > title.len()).then_some(text)
}

/// Whether an OpenCode dialog can own the keys, also when its text is not readable:
/// Enter confirms its selected option, which starts at `Allow once`. Any mark of a
/// dialog counts, however its rows are broken. The mini status row as the last content
/// proves the composer, so the same words in the transcript above it do not count.
/// A narrow terminal shows no `ctrl+p menu` in that row. The `┃` frame of the composer is
/// the proof there: no recorded dialog has it, and a mark in the frame or below it still
/// counts (`opencode-2.5.1-mini-dialog-words-30-columns-3907.*`).
pub fn opencode_dialog_owns_keys(screen_rows: &[impl AsRef<str>]) -> bool {
    const MARKS: [&str; 5] = [
        "Allow once",
        "Always allow",
        "Allow always",
        "enter confirm",
        "esc reject",
    ];
    let composer = screen_rows
        .iter()
        .rev()
        .map(AsRef::as_ref)
        .find(|row: &&str| !row.trim().is_empty())
        .is_some_and(|row| row.trim_end().ends_with(" · ctrl+p menu"));
    if composer {
        return false;
    }
    let framed = crate::chrome::find_opencode_composer(screen_rows)
        .filter(|&composer| screen_rows[composer].as_ref().starts_with('┃'));
    let live_rows = &screen_rows[framed.unwrap_or(0)..];
    let text = words(live_rows).collect::<Vec<_>>().join(" ");
    text.contains('⇆')
        || live_rows
            .iter()
            .any(|row| row.as_ref().trim_start_matches(['┃', ' ']).starts_with('△'))
        || MARKS.iter().any(|mark| text.contains(mark))
}
