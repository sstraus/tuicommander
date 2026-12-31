//! Work is an identifier, not a copied or pinned source document.
use super::*;

pub(crate) const WORK_SCHEMA: &str = "CREATE TABLE bot_requests (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 text TEXT NOT NULL, source_json TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('queued','working','needs_you','done')));";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Source {
    Story,
    Plan,
    Issue,
    Pr,
    Request,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(inline)]
pub struct WorkItemRef {
    pub source: Source,
    pub id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RequestState {
    Queued,
    Working,
    NeedsYou,
    Done,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    pub reference: WorkItemRef,
    pub bot_id: String,
    pub text: String,
    pub source_object: serde_json::Value,
    pub state: RequestState,
}
#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Command {
    Create {
        bot_id: String,
        text: String,
        source_object: serde_json::Value,
    },
    Get {
        id: String,
    },
    State {
        id: String,
        state: RequestState,
    },
}
fn invalid(error: &str) -> BotError {
    BotError::InvalidInput {
        error: error.into(),
    }
}
fn number(id: &str) -> Result<i64, BotError> {
    id.strip_prefix("R-")
        .and_then(|id| id.parse().ok())
        .filter(|id: &i64| *id > 0)
        .ok_or_else(|| invalid("request id must be R- followed by a positive integer"))
}
pub(super) fn read_request(conn: &Connection, id: &str) -> Result<Request, BotError> {
    let (bot_id, text, json, state): (String, String, String, String) = conn
        .query_row(
            "SELECT bot_id,text,source_json,state FROM bot_requests WHERE id=?1",
            [number(id)?],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(store_error)?
        .ok_or(BotError::NotFound)?;
    let mut request = Request {
        reference: WorkItemRef {
            source: Source::Request,
            id: format!("R-{}", number(id)?),
        },
        bot_id,
        text,
        source_object: serde_json::from_str(&json).map_err(store_error)?,
        state: serde_json::from_value(serde_json::Value::String(state)).map_err(store_error)?,
    };
    if let Some(attempt) = handoff_attempts::attempt(&request)? {
        request.source_object["attempt"] = serde_json::to_value(attempt).map_err(store_error)?;
    }
    Ok(request)
}
pub(crate) fn execute_at(path: &Path, command: Command) -> Result<Request, BotError> {
    let mut conn = connect(path)?;
    if let Command::Get { id } = &command {
        return read_request(&conn, id);
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let id = match command {
        Command::Create {
            bot_id,
            text,
            source_object,
        } => {
            if text.trim().is_empty() {
                return Err(invalid("request text must not be empty"));
            }
            if read(&tx, &bot_id)?.deleted_ms.is_some() {
                return Err(BotError::NotFound);
            }
            tx.execute(
                "INSERT INTO bot_requests(bot_id,text,source_json,state) VALUES(?1,?2,?3,'queued')",
                params![
                    bot_id,
                    text,
                    serde_json::to_string(&source_object).map_err(store_error)?
                ],
            )
            .map_err(store_error)?;
            format!("R-{}", tx.last_insert_rowid())
        }
        Command::Get { id } => id,
        Command::State { id, state } => {
            tx.execute(
                "UPDATE bot_requests SET state=?2 WHERE id=?1",
                params![
                    number(&id)?,
                    serde_json::to_value(state).map_err(store_error)?.as_str()
                ],
            )
            .map_err(store_error)?;
            id
        }
    };
    let request = read_request(&tx, &id)?;
    tx.commit().map_err(store_error)?;
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Catches: copied work revisions, lost request context, receipt reuse and orphaned requests.
    #[test]
    fn simple_references_and_request_receipts_use_the_bot_lifetime() {
        let dir = tempfile::Builder::new()
            .tempdir_in(crate::test_support::test_temp_root())
            .unwrap();
        let path = dir.path().join(crate::db::TUIC_DB);
        let bot =
            super::super::create_at(&path, super::super::tests::input(BotType::Orchestrator), 1)
                .unwrap();
        for (source, name) in [
            (Source::Story, "story"),
            (Source::Issue, "issue"),
            (Source::Pr, "pr"),
            (Source::Request, "request"),
        ] {
            assert_eq!(
                serde_json::to_value(WorkItemRef {
                    source,
                    id: "item".into()
                })
                .unwrap(),
                serde_json::json!({"source":name,"id":"item"})
            );
        }
        assert!(
            serde_json::from_value::<WorkItemRef>(
                serde_json::json!({"source":"story","id":"s","revision":"old"})
            )
            .is_err()
        );
        let request = execute_at(
            &path,
            Command::Create {
                bot_id: bot.id.clone(),
                text: "do the work".into(),
                source_object: serde_json::json!({"kind":"chat"}),
            },
        )
        .unwrap();
        assert_eq!(request.reference.id, "R-1");
        let saved = execute_at(&path, Command::Get { id: "R-1".into() }).unwrap();
        assert_eq!(saved.text, "do the work");
        assert_eq!(saved.source_object, serde_json::json!({"kind":"chat"}));
        assert_eq!(saved.bot_id, bot.id);
        assert_eq!(saved.state, RequestState::Queued);
        for state in [
            RequestState::Working,
            RequestState::NeedsYou,
            RequestState::Done,
        ] {
            assert_eq!(
                execute_at(
                    &path,
                    Command::State {
                        id: "R-1".into(),
                        state
                    }
                )
                .unwrap()
                .state,
                state
            );
        }
        assert!(execute_at(&path, Command::Get { id: "R-0".into() }).is_err());
        assert!(matches!(
            execute_at(&path, Command::Get { id: "R-99".into() }),
            Err(BotError::NotFound)
        ));
        super::super::delete_at(&path, &bot.id, 10).unwrap();
        assert!(execute_at(&path, Command::Get { id: "R-1".into() }).is_ok());
        super::super::expire(&path, 11).unwrap();
        assert!(matches!(
            execute_at(&path, Command::Get { id: "R-1".into() }),
            Err(BotError::NotFound)
        ));
        let next_bot =
            super::super::create_at(&path, super::super::tests::input(BotType::Orchestrator), 12)
                .unwrap();
        let next = execute_at(
            &path,
            Command::Create {
                bot_id: next_bot.id,
                text: "next".into(),
                source_object: serde_json::Value::Null,
            },
        )
        .unwrap();
        assert_eq!(next.reference.id, "R-2");
    }
}
