use super::*;
use serde_json::Value;
use std::sync::Mutex;

fn c(id: &str, login: &str, bot: bool, body: &str, at: &str) -> ConversationComment {
    ConversationComment {
        id: id.into(),
        login: login.into(),
        bot,
        body: body.into(),
        created_at: at.into(),
        url: Some(format!("https://example.test/c/{id}")),
    }
}

const HELP: &str = "## Commands\n| Command | What |\n|---|---|\n| `@reviewer full review` | Review all files again |\n| `@reviewer resolve` | Resolve all its threads |\nAlso `/recheck` - re-run the dependency scan\nNot a command: `cargo test`";

// Catches: commands invented from any inline code (`cargo test`), or descriptions
// carrying table pipes into the autocomplete.
#[test]
fn reads_commands_only_from_the_bots_own_help_text() {
    let view = analyze(vec![c(
        "1",
        "reviewer[bot]",
        true,
        HELP,
        "2026-12-09T10:00:00Z",
    )]);
    assert_eq!(view.bots, vec!["reviewer"]);
    let got: Vec<(&str, &str)> = view
        .commands
        .iter()
        .map(|c| (c.command.as_str(), c.description.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("@reviewer full review", "Review all files again"),
            ("@reviewer resolve", "Resolve all its threads"),
            ("/recheck", "re-run the dependency scan"),
        ]
    );
}

// Catches: a bot reply grouped under the wrong command, a quoted reply labelled
// as a weak time-order match, or a question back not flagged.
#[test]
fn groups_bot_replies_under_the_command_that_addressed_them() {
    let view = analyze(vec![
        c("1", "reviewer[bot]", true, HELP, "2026-12-09T10:00:00Z"),
        c(
            "2",
            "alice",
            false,
            "@reviewer full review please",
            "2026-12-09T10:01:00Z",
        ),
        c(
            "3",
            "reviewer[bot]",
            true,
            "> @reviewer full review please\n\nStarted.",
            "2026-12-09T10:02:00Z",
        ),
        c(
            "4",
            "reviewer[bot]",
            true,
            "Should the tests go in tests/?",
            "2026-12-09T10:03:00Z",
        ),
        c("5", "bob", false, "/recheck", "2026-12-09T10:04:00Z"),
        c(
            "6",
            "reviewer[bot]",
            true,
            "Scan done.",
            "2026-12-09T10:05:00Z",
        ),
    ]);
    let addressed: Vec<&str> = view
        .addressed
        .iter()
        .map(|a| a.comment_id.as_str())
        .collect();
    assert_eq!(addressed, vec!["2", "5"]);
    let links: Vec<(&str, &str, &str, bool)> = view
        .replies
        .iter()
        .map(|r| {
            (
                r.reply_id.as_str(),
                r.command_id.as_str(),
                r.matched,
                r.asks,
            )
        })
        .collect();
    assert_eq!(
        links,
        vec![
            ("3", "2", "quote", false),
            ("4", "2", "order", true),
            ("6", "5", "order", false),
        ]
    );
}

// Catches: `@reviewer-bot` or an e-mail address counted as a mention of `reviewer`.
#[test]
fn a_mention_must_be_the_whole_handle() {
    let view = analyze(vec![
        c("1", "reviewer[bot]", true, "hi", "2026-12-09T10:00:00Z"),
        c(
            "2",
            "alice",
            false,
            "ask @reviewer-bot or ops@reviewer",
            "2026-12-09T10:01:00Z",
        ),
    ]);
    assert_eq!(view.addressed, Vec::<CommandEntry>::new());
}

// Catches: the renderer's tri-state cycle reaching GitHub, or more than one line changed.
#[test]
fn toggles_one_task_line_between_two_states() {
    let body = "Extra actions:\n- [ ] Generate tests\n  * [x] Re-run review\n- [~] Later";
    assert_eq!(
        toggle_task_line(body, 1).unwrap(),
        "Extra actions:\n- [x] Generate tests\n  * [x] Re-run review\n- [~] Later"
    );
    assert_eq!(
        toggle_task_line(body, 2).unwrap(),
        "Extra actions:\n- [ ] Generate tests\n  * [ ] Re-run review\n- [~] Later"
    );
    assert!(toggle_task_line(body, 3).is_err());
    assert!(toggle_task_line(body, 0).is_err());
}

struct Stub {
    body: &'static str,
    can_update: bool,
    patches: Mutex<Vec<Value>>,
}
impl PrApi for Stub {
    fn graphql(
        &self,
        _query: &str,
        _vars: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        std::future::ready(Ok(
            json!({"data":{"node":{"viewerCanUpdate": self.can_update}}}),
        ))
    }
    fn rest(
        &self,
        method: &str,
        _endpoint: &str,
        body: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        if method == "PATCH" {
            self.patches.lock().unwrap().push(body.clone());
            return std::future::ready(Ok(body));
        }
        std::future::ready(Ok(json!({"body": self.body, "node_id": "IC_1"})))
    }
}

fn toggle(expected: &str) -> CheckboxToggle {
    CheckboxToggle {
        repo_path: "/repo".into(),
        comment_id: "42".into(),
        expected_body: expected.into(),
        line: 0,
    }
}

// Catches: a write over a bot comment that changed after it was shown, or an
// edit attempted without the right to update the comment.
#[tokio::test]
async fn checkbox_write_refuses_a_changed_body_or_missing_rights() {
    let changed = Stub {
        body: "- [ ] b",
        can_update: true,
        patches: Mutex::new(vec![]),
    };
    assert!(
        toggle_checkbox(&changed, &toggle("- [ ] a"))
            .await
            .unwrap_err()
            .contains("changed")
    );
    let locked = Stub {
        body: "- [ ] a",
        can_update: false,
        patches: Mutex::new(vec![]),
    };
    assert!(
        toggle_checkbox(&locked, &toggle("- [ ] a"))
            .await
            .unwrap_err()
            .contains("cannot edit")
    );
    assert!(
        changed.patches.lock().unwrap().is_empty() && locked.patches.lock().unwrap().is_empty()
    );
    let open = Stub {
        body: "- [ ] a\r\nrest",
        can_update: true,
        patches: Mutex::new(vec![]),
    };
    assert_eq!(
        toggle_checkbox(&open, &toggle("- [ ] a\nrest"))
            .await
            .unwrap(),
        "- [x] a\nrest"
    );
}
