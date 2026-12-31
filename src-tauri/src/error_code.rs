//! One machine-readable code for backend errors the UI or an HTTP status depends on.
//!
//! An error string is `<code>: <message>`. The code is the contract: callers match
//! `ErrorCode::parse`, never the message, so rewording a message cannot change behavior.
//! The TypeScript twin is `src/utils/errorCode.ts`; `error_codes_match_the_typescript_list`
//! keeps the two lists equal.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    /// The object changed after the caller read it.
    StaleRevision,
    /// The named object does not exist.
    NotFound,
    /// The PR head moved since the user reviewed it.
    HeadChanged,
    /// GitHub refused the chosen merge method.
    MethodNotAllowed,
    /// GitHub says the PR is already merged.
    AlreadyMerged,
    /// The current state refuses a valid request (stale, replayed or terminal).
    Conflict,
    /// The request itself is malformed.
    Invalid,
    /// The caller may not act on this object.
    Forbidden,
    /// A native agent caller has no backend capability binding.
    CallerUnbound,
    /// A first delivery start needs an explicit project test command.
    DeliveryVerificationRequired,
}

/// RPC boundary representation shared by HTTP and desktop IPC. Keep the
/// original display string for existing clients; decisions use the code field.
#[derive(serde::Serialize)]
pub(crate) struct RpcError {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

impl From<String> for RpcError {
    fn from(error: String) -> Self {
        let code = ErrorCode::parse(&error).map(ErrorCode::as_str);
        Self { error, code }
    }
}

impl RpcError {
    pub(crate) fn from_refusal(error: String) -> Self {
        let code = ErrorCode::parse_refusal(&error).map(ErrorCode::as_str);
        Self { error, code }
    }
}

impl ErrorCode {
    pub(crate) const ALL: [ErrorCode; 10] = [
        ErrorCode::StaleRevision,
        ErrorCode::NotFound,
        ErrorCode::HeadChanged,
        ErrorCode::MethodNotAllowed,
        ErrorCode::AlreadyMerged,
        ErrorCode::Conflict,
        ErrorCode::Invalid,
        ErrorCode::Forbidden,
        ErrorCode::CallerUnbound,
        ErrorCode::DeliveryVerificationRequired,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            ErrorCode::StaleRevision => "stale_revision",
            ErrorCode::NotFound => "not_found",
            ErrorCode::HeadChanged => "head_changed",
            ErrorCode::MethodNotAllowed => "method_not_allowed",
            ErrorCode::AlreadyMerged => "already_merged",
            ErrorCode::Conflict => "conflict",
            ErrorCode::Invalid => "invalid",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::CallerUnbound => "caller_unbound",
            ErrorCode::DeliveryVerificationRequired => "delivery_verification_required",
        }
    }

    /// The one serializer: `<code>: <message>`.
    pub(crate) fn coded(self, message: impl std::fmt::Display) -> String {
        format!("{}: {message}", self.as_str())
    }

    /// The code at the start of an error string, if any.
    pub(crate) fn parse(error: &str) -> Option<ErrorCode> {
        let (head, _) = error.split_once(": ")?;
        Self::ALL.into_iter().find(|code| code.as_str() == head)
    }

    /// Only the script handler's wrapper preserves its inner refusal code.
    pub(crate) fn parse_refusal(error: &str) -> Option<ErrorCode> {
        Self::parse(
            error
                .strip_prefix("host handler host.script@1 refused: ")
                .unwrap_or(error),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_only_the_leading_code() {
        let text = ErrorCode::StaleRevision.coded("the story changed");
        assert_eq!(ErrorCode::parse(&text), Some(ErrorCode::StaleRevision));
        assert_eq!(ErrorCode::parse("note: not_found: later"), None);
        assert_eq!(ErrorCode::parse("stale story revision"), None);
    }

    // Catches: a code added on one side only, so the UI never recognizes it.
    #[test]
    fn error_codes_match_the_typescript_list() {
        let ts = include_str!("../../src/utils/errorCode.ts");
        for code in ErrorCode::ALL {
            assert!(ts.contains(&format!("\"{}\"", code.as_str())), "{code:?}");
        }
        assert_eq!(ts.matches("// code").count(), ErrorCode::ALL.len());
    }
}
