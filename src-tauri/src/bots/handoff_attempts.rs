//! Attempt-local exchanges live in the existing hand receipt, with its bot lifetime.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Attempt {
    pub id: String,
    pub worker_session: String,
    #[serde(default)]
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Question {
    pub id: String,
    pub asker: String,
    pub text: String,
    pub asked_ms: i64,
    pub source_ref: String,
    pub answer: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Answer {
    pub answerer: String,
    pub text: String,
    pub answered_ms: i64,
    pub routed_to_user: bool,
}

impl Attempt {
    pub(crate) fn new(worker_session: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            worker_session,
            questions: Vec::new(),
        }
    }
}

pub(super) fn attempt(receipt: &work::Request) -> Result<Option<Attempt>, BotError> {
    receipt
        .source_object
        .get("attempt")
        .filter(|value| value.is_object())
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(store_error)
}

fn save(conn: &Connection, receipt: &work::Request, attempt: &Attempt) -> Result<(), BotError> {
    conn.execute(
        "UPDATE bot_requests SET source_json=json_set(source_json,'$.attempt',json(?2)) WHERE id=?1",
        params![receipt.reference.id.trim_start_matches("R-").parse::<i64>().map_err(store_error)?, serde_json::to_string(attempt).map_err(store_error)?],
    ).map_err(store_error)?;
    Ok(())
}

/// Returns receipt and durable attempt ids and whether the question is unanswered.
/// Legacy receipts acquire their exchange in place; no worker output is copied.
pub(crate) fn question_at(
    path: &Path,
    worker: &str,
    id: &str,
    text: &str,
    source_ref: &str,
    now: i64,
) -> Result<Option<(String, String, bool)>, BotError> {
    if !path.exists() {
        return Ok(None);
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let receipt_id: Option<i64> = tx.query_row(
        "SELECT id FROM bot_requests WHERE json_extract(source_json,'$.attempt.workerSession')=?1 OR json_extract(source_json,'$.dispatch.session')=?1 ORDER BY id DESC LIMIT 1",
        [worker], |row| row.get(0),
    ).optional().map_err(store_error)?;
    let Some(receipt_id) = receipt_id else {
        return Ok(None);
    };
    let receipt = work::read_request(&tx, &format!("R-{receipt_id}"))?;
    let mut attempt = match attempt(&receipt)? {
        Some(attempt) => attempt,
        None => Attempt::new(worker.into()),
    };
    let pending = match attempt.questions.iter().find(|q| q.id == id) {
        Some(question) => question.answer.is_none(),
        None => {
            attempt.questions.push(Question {
                id: id.into(),
                asker: worker.into(),
                text: text.into(),
                asked_ms: now,
                source_ref: source_ref.into(),
                answer: None,
            });
            save(&tx, &receipt, &attempt)?;
            true
        }
    };
    tx.commit().map_err(store_error)?;
    Ok(Some((receipt.reference.id, attempt.id, pending)))
}

/// Records an answer already given through the question's native channel. This
/// is evidence, not permission to answer an approval or to type into a modal.
pub(crate) fn answer_at(
    path: &Path,
    receipt_id: &str,
    attempt_id: &str,
    question_id: &str,
    answer: Answer,
) -> Result<work::Request, BotError> {
    if answer.answerer.trim().is_empty() || answer.text.trim().is_empty() {
        return Err(BotError::InvalidInput {
            error: "answerer and answer text must not be empty".into(),
        });
    }
    let mut conn = connect(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(store_error)?;
    let receipt = work::read_request(&tx, receipt_id)?;
    let mut attempt = attempt(&receipt)?
        .filter(|a| a.id == attempt_id)
        .ok_or(BotError::NotFound)?;
    let question = attempt
        .questions
        .iter_mut()
        .find(|q| q.id == question_id)
        .ok_or(BotError::NotFound)?;
    if let Some(saved) = &question.answer {
        if saved.answerer != answer.answerer
            || saved.text != answer.text
            || saved.routed_to_user != answer.routed_to_user
        {
            return Err(BotError::InvalidInput {
                error: "This question already has a different answer".into(),
            });
        }
    } else {
        question.answer = Some(answer);
        save(&tx, &receipt, &attempt)?;
    }
    let receipt = work::read_request(&tx, receipt_id)?;
    tx.commit().map_err(store_error)?;
    Ok(receipt)
}

pub(crate) fn question_pending_at(
    path: &Path,
    worker: &str,
    question_id: &str,
) -> Result<Option<bool>, BotError> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = connect(path)?;
    let row: Option<(String, String)> = conn.query_row(
        "SELECT source_json,bot_id FROM bot_requests WHERE json_extract(source_json,'$.attempt.workerSession')=?1 ORDER BY id DESC LIMIT 1",
        [worker], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(store_error)?;
    let Some((json, owner)) = row else {
        return Ok(None);
    };
    let source: serde_json::Value = serde_json::from_str(&json).map_err(store_error)?;
    let attempt: Attempt =
        serde_json::from_value(source["attempt"].clone()).map_err(store_error)?;
    if get_at(path, &owner)?.deleted_ms.is_some() {
        return Ok(Some(false));
    }
    Ok(attempt
        .questions
        .iter()
        .find(|q| q.id == question_id)
        .map(|q| q.answer.is_none()))
}

/// Keep only an explicit question from normal mail; reports themselves stay in
/// the normal inbox and do not create a second result or decision ledger.
pub(crate) fn observe_question_at(
    path: &Path,
    recipient: &str,
    message: &crate::state::AgentMessage,
) -> Result<(), BotError> {
    let Some(question) = message
        .report
        .as_ref()
        .and_then(|report| report.question.as_ref())
    else {
        return Ok(());
    };
    if !path.exists() {
        return Ok(());
    }
    let conn = connect(path)?;
    let owned: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_requests WHERE bot_id=?1 AND json_extract(source_json,'$.attempt.workerSession')=?2)",
        params![recipient, message.from_tuic_session], |row| row.get(0),
    ).map_err(store_error)?;
    if owned {
        question_at(
            path,
            &message.from_tuic_session,
            &question.id,
            &question.text,
            &format!("mail:{}", message.id),
            crate::db::retention::now_ms(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
