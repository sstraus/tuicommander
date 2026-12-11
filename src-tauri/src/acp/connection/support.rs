//! Small wire helpers of the connection actor, kept apart so the actor stays readable.

use std::path::PathBuf;

use crate::acp::schema as acp;

use crate::acp::{AcpClientError, AcpConnectionId};

/// How a turn ended, as an idle `state_update` reports it.
///
/// The prompt response does not carry this: in protocol v2 it only names the
/// message that was inserted, and the turn ends when the agent says it is idle.
pub(in crate::acp) struct TurnEnd {
    pub(in crate::acp) stop_reason: acp::StopReason,
    pub(in crate::acp) usage: Option<acp::Usage>,
}

/// The error an idle `stop_reason: error` carries, as the same error type a
/// refused prompt produces.
pub(in crate::acp) fn stop_error(
    connection_id: AcpConnectionId,
    failure: &acp::ErrorStopReason,
) -> AcpClientError {
    let (message, code, data) = match failure.error.as_deref() {
        Some(error) => (
            error.message.clone(),
            Some(i32::from(error.code)),
            error.data.clone(),
        ),
        None => ("The agent reported an error".to_owned(), None, None),
    };
    let mut error = AcpClientError::agent_error(connection_id, None, message);
    error.agent_code = code;
    error.agent_data = data.map(Box::new);
    error
}

/// The `session/prompt` request for one submission.
///
/// Every submission carries an idempotency key. A caller retrying one
/// submission passes the key it sent the first time, so the agent answers the
/// same `messageId` without inserting the prompt twice; otherwise a fresh UUID
/// is minted, never shared by two submissions.
pub(in crate::acp) fn prompt_request(
    session_id: &acp::SessionId,
    idempotency_key: Option<String>,
    prompt: Vec<acp::ContentBlock>,
    meta: Option<acp::Meta>,
) -> Result<acp::PromptRequest, AcpClientError> {
    let key = idempotency_key.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let key = acp::IdempotencyKey::new(key)
        .map_err(|error| AcpClientError::invalid_input(format!("idempotency key: {error}")))?;
    Ok(acp::PromptRequest::new(session_id.clone(), prompt)
        .idempotency_key(key)
        .meta(meta))
}

pub(in crate::acp) fn absolute_paths(paths: &[PathBuf]) -> Vec<acp::AbsolutePath> {
    paths.iter().cloned().map(Into::into).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_of(key: Option<&str>) -> String {
        prompt_request(
            &acp::SessionId::from("s"),
            key.map(str::to_owned),
            Vec::new(),
            None,
        )
        .expect("a valid key")
        .idempotency_key
        .expect("every submission carries a key")
        .as_ref()
        .to_owned()
    }

    // Catches: a missing key, a non-UUID minted key, one key shared by two
    // submissions (the agent would drop the second prompt as a duplicate), or
    // a retry sent under a new key (the agent would insert it twice).
    #[test]
    fn each_submission_carries_its_own_key_and_a_retry_resends_it() {
        let minted = key_of(None);
        assert!(uuid::Uuid::parse_str(&minted).is_ok(), "{minted}");
        assert_ne!(minted, key_of(None), "a new submission gets a new key");
        assert_eq!(key_of(Some("retry-of-one")), "retry-of-one");
    }
}
