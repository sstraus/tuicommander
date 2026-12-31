use super::*;
use crate::acp::{AcpHoldState, EgoHoldRequest};

// Catches a remembered early Resume escaping the old actor when the actual bot
// program-selection path replaces it, rather than only testing manager teardown.
#[tokio::test]
async fn changing_program_discards_the_old_pending_resume() {
    bounded(async {
        let bot = Fixture::new();
        let recorded = include_str!("../../../../tests/fixtures/acp/ego-pause-settlement.jsonl");
        let mut steps = Vec::new();
        let mut started = false;
        for line in recorded.lines().filter(|line| line.starts_with('{')) {
            let mut step: Value = serde_json::from_str(line).unwrap();
            if step["method"] == "session/new" {
                started = true;
            }
            if !started {
                continue;
            }
            // Only the session identity changes; every agent frame is recorded.
            let remapped = step
                .to_string()
                .replace("1221c2fc-16a9-58cf-892d-b220a3a1ba94", "ego-1");
            step = serde_json::from_str(&remapped).unwrap();
            let pending = step["to"] == "c4";
            steps.push(step);
            if pending {
                break;
            }
        }
        steps.push(json!({"step":"await_file","path":"finish-old-turn"}));
        let finished: Value = recorded
            .lines()
            .filter(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|row| {
                row.pointer("/params/update/stopReason")
                    .and_then(Value::as_str)
                    == Some("end_turn")
            })
            .unwrap();
        steps.push(
            serde_json::from_str(
                &finished
                    .to_string()
                    .replace("1221c2fc-16a9-58cf-892d-b220a3a1ba94", "ego-1"),
            )
            .unwrap(),
        );
        bot.next_process("ego", &steps);
        BotRuntime::submit_bound(&bot.state, bot.id.clone(), "first".into())
            .await
            .unwrap();
        let live = bot.live();
        let request = |id: &str| EgoHoldRequest {
            session_id: live.session_id.clone().into(),
            request_id: id.parse().unwrap(),
        };
        assert_eq!(
            bot.state
                .acp
                .pause_turn(
                    live.connection_id,
                    request("8436f042-2764-4d4c-b0a0-4e7f6e8cd374")
                )
                .await
                .unwrap()
                .state,
            AcpHoldState::Pending
        );
        assert_eq!(
            bot.state
                .acp
                .resume_turn(
                    live.connection_id,
                    request("2c0f16e2-d6b8-4f1a-bb5e-c5328829dec9")
                )
                .await
                .unwrap()
                .state,
            AcpHoldState::Pending
        );
        let mut steps = opens("session/new", bot.adapter(), "claude-after");
        steps.extend(turn("claude-after", None));
        bot.next_process("claude", &steps);
        bot.save(bot.selected("claude")).await;
        // Program changes wait for the in-flight turn; finish it without the pause.
        // Only then does the production handover replace the connection owner.
        assert_eq!(bot.live().connection_id, live.connection_id);
        bot.release("ego", "finish-old-turn");
        bot.settled("claude-after", 1).await;
        assert_ne!(bot.live().connection_id, live.connection_id);
        assert_eq!(bot.live().session_id, "claude-after");
        assert!(
            bot.state
                .acp
                .snapshot(live.connection_id)
                .unwrap()
                .settlement
                .is_some()
        );
        assert_eq!(bot.bot().definition.harness, "claude");
        bot.end_process().await;
    })
    .await;
}
