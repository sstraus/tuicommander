//! Caller refusals of the neutral workflow action, told apart from real faults.
//!
//! The domain reports every failure as a `String`. Each refusal text is built here
//! with its `ErrorCode` prefix (`<code>: <message>`), and `classify` reads only that
//! code, never the message, so a reworded refusal cannot turn back into a server
//! fault. Errors without a code are faults.
//!
//! DEFERRED (2026-11-16) — unknown effect keys still return 500. Their error text
//! also describes an internal callback identity mismatch, so classifying that
//! text wholesale would hide faults.

/// `<code>: <text>` at compile time; `refusal_codes_match_error_code` ties each code literal to `ErrorCode`.
macro_rules! refusal_text {
    ($code:literal, $text:literal) => {
        concat!($code, ": ", $text)
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The named object does not exist.
    NotFound,
    /// The request was valid but the current state refuses it (stale or replayed).
    Conflict,
    /// The request itself is malformed.
    Invalid,
    /// The caller may not act on this object.
    Forbidden,
}

pub(crate) const PUBLICATION_NOT_FOUND: &str =
    refusal_text!("not_found", "neutral publication not found: ");
pub(crate) const DRAFT_NOT_FOUND: &str =
    refusal_text!("not_found", "neutral draft not found in project");
pub(crate) const PRESET_NOT_FOUND: &str = refusal_text!("not_found", "activity preset not found");
pub(crate) const RUN_NOT_FOUND: &str = refusal_text!("not_found", "neutral run not found");

pub(crate) const NATIVE_CALLER_UNBOUND: &str = refusal_text!(
    "caller_unbound",
    "native caller has no backend capability binding"
);

pub(crate) const ANSWER_BINDING_NOT_FOUND: &str =
    refusal_text!("not_found", "native trusted caller/run binding unavailable");
pub(crate) const OPERATOR_ANSWER_CONFLICT: &str = refusal_text!(
    "conflict",
    "operator answer differs from exact current wait/sequence/reason"
);
pub(crate) const OPERATOR_SUBJECT_STALE: &str = refusal_text!(
    "conflict",
    "operator wait is no longer the current owned subject"
);

pub(crate) const APPROVAL_STALE: &str = refusal_text!(
    "conflict",
    "neutral approval is expired, stale or already answered"
);
pub(crate) const DRAFT_REVISION_CHANGED: &str =
    refusal_text!("conflict", "neutral draft revision changed");
pub(crate) const PUBLICATION_REVISION_STALE: &str =
    refusal_text!("conflict", "stale neutral workflow revision");
pub(crate) const SEQUENCE_CHANGED: &str = refusal_text!(
    "conflict",
    "neutral execution sequence changed; retry from current snapshot"
);

/// A lost sequence race, which the caller retries from the current snapshot.
/// Exact match: a fault whose text merely mentions the phrase stays a fault.
pub(crate) fn is_sequence_changed(error: &str) -> bool {
    error == SEQUENCE_CHANGED
}
pub(crate) const COMMAND_IDENTITY_REUSED: &str = refusal_text!(
    "conflict",
    "neutral command identity reused with different arguments"
);
pub(crate) const REQUEST_IDENTITY_REUSED: &str = refusal_text!(
    "conflict",
    "neutral request identity was reused with different arguments"
);
pub(crate) fn descriptor_republish_required(
    id: &str,
    revision: i64,
    descriptor: &crate::workflows::catalog::DescriptorId,
) -> String {
    format!(
        "conflict: workflow definition {id}@{revision} pins an obsolete {}/{}@{} contract; republish the definition before starting or resuming it",
        descriptor.namespace, descriptor.name, descriptor.version
    )
}

pub(crate) const RUN_TERMINAL: &str = refusal_text!("conflict", "neutral run is terminal");
pub(crate) const RUN_DEADLINE_ELAPSED: &str =
    refusal_text!("conflict", "neutral run deadline elapsed");
pub(crate) const MUTATION_RESOLUTION_STATE: &str = refusal_text!(
    "conflict",
    "mutation resolution requires an ended run with an unresolved dispatched mutation"
);
pub(crate) const MUTATION_RESOLUTION_EVIDENCE: &str = refusal_text!(
    "invalid",
    "mutation resolution requires nonempty evidence of at most 4096 bytes"
);
pub(crate) const MUTATION_RESOLUTION_IMMUTABLE: &str =
    refusal_text!("conflict", "mutation reconciliation evidence is immutable");
pub(crate) const OPERATION_VERSION_STALE: &str =
    refusal_text!("conflict", "stale reusable operation version");
pub(crate) const OPERATION_VERSION_INVALID: &str =
    refusal_text!("invalid", "invalid reusable operation version");
pub(crate) const SCRIPT_AUTHORING_INVALID: &str =
    refusal_text!("invalid", "invalid script authoring:");
pub(crate) const SCRIPT_POLICY_INVALID: &str = refusal_text!("invalid", "invalid script policy:");

pub(crate) const PROJECT_NOT_ABSOLUTE: &str =
    refusal_text!("invalid", "project must be an absolute path");
pub(crate) const INVALID_CURSOR: &str =
    refusal_text!("invalid", "invalid neutral event cursor or limit");
pub(crate) const COMMAND_NEEDS_IDENTITY: &str =
    refusal_text!("invalid", "neutral command requires an identity");
pub(crate) const DRAFT_NAME_INVALID: &str =
    refusal_text!("invalid", "neutral draft requires a bounded nonempty name");
pub(crate) const DRAFT_TOO_LARGE: &str = refusal_text!("invalid", "neutral draft is too large");
pub(crate) const STORY_ID_INVALID: &str =
    refusal_text!("invalid", "story id must be nonempty and contain no ':'");
pub(crate) const DELIVERY_KEY_INVALID: &str = refusal_text!(
    "invalid",
    "delivery key must be nonempty and at most 200 bytes"
);
pub(crate) const DELIVERY_KEY_RESERVED: &str = refusal_text!(
    "invalid",
    "request ID prefix story-delivery: is reserved for StartDelivery"
);
pub(crate) const DELIVERY_LEGACY_PUBLICATION: &str = refusal_text!(
    "conflict",
    "legacy delivery publication does not pin the current candidate scripts"
);
pub(crate) const CHILD_CROSS_PROJECT: &str =
    refusal_text!("invalid", "cross-project child dispatch is not supported");
pub(crate) const OPERATOR_WAIT_TYPED: &str = refusal_text!(
    "invalid",
    "operator wait requires typed operator_answer, not effect approval"
);

pub(crate) const PR_URL_INVALID: &str = refusal_text!(
    "invalid",
    "pull request URL must be https://<host>/<owner>/<repo>/pull/<number>: "
);
pub(crate) const PR_REPOSITORY_MISMATCH: &str = refusal_text!(
    "invalid",
    "pull request does not belong to the GitHub repository of this project: "
);
pub(crate) const PR_REVIEW_NOT_CONFIGURED: &str = refusal_text!(
    "not_found",
    "no GitHub pull_request trigger binding in this project reviews "
);
pub(crate) const PR_REVIEW_BINDING_NOT_FOUND: &str = refusal_text!(
    "not_found",
    "pull_request trigger binding not found for this repository: "
);
pub(crate) const PR_REVIEW_AMBIGUOUS: &str = refusal_text!(
    "conflict",
    "several pull_request trigger bindings review this repository; choose one of: "
);
pub(crate) const PR_NOT_OPEN: &str = refusal_text!("conflict", "pull request is not open: #");

pub(crate) const RUN_FOREIGN_PROJECT: &str =
    refusal_text!("forbidden", "neutral run does not belong to project");
pub(crate) const PUBLICATION_FOREIGN_PROJECT: &str = refusal_text!(
    "forbidden",
    "neutral publication does not belong to project"
);
pub(crate) const OPERATOR_CONSENT_OWNER: &str = refusal_text!(
    "forbidden",
    "operator consent requires authenticated human owner and exact run"
);
pub(crate) const ANSWER_AUTHORITY: &str = refusal_text!(
    "forbidden",
    "native answer requires authenticated owner or bound Operator agent"
);

/// `None` means a fault: the caller did nothing wrong that this action can name.
pub(crate) fn classify(error: &str) -> Option<Refusal> {
    use crate::error_code::ErrorCode;
    match ErrorCode::parse_refusal(error)? {
        ErrorCode::NotFound => Some(Refusal::NotFound),
        ErrorCode::StaleRevision | ErrorCode::Conflict => Some(Refusal::Conflict),
        ErrorCode::Invalid => Some(Refusal::Invalid),
        ErrorCode::Forbidden | ErrorCode::CallerUnbound => Some(Refusal::Forbidden),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a refusal constant whose code literal drifted from its class, a reworded refusal
    // turning into a fault, and a fault whose text merely resembles a refusal.
    #[test]
    fn classify_reads_the_code_of_every_refusal_and_leaves_faults_alone() {
        for (text, kind) in [
            (PUBLICATION_NOT_FOUND, Refusal::NotFound),
            (DRAFT_NOT_FOUND, Refusal::NotFound),
            (PRESET_NOT_FOUND, Refusal::NotFound),
            (RUN_NOT_FOUND, Refusal::NotFound),
            (ANSWER_BINDING_NOT_FOUND, Refusal::NotFound),
            (PR_REVIEW_NOT_CONFIGURED, Refusal::NotFound),
            (PR_REVIEW_BINDING_NOT_FOUND, Refusal::NotFound),
            (OPERATOR_ANSWER_CONFLICT, Refusal::Conflict),
            (OPERATOR_SUBJECT_STALE, Refusal::Conflict),
            (APPROVAL_STALE, Refusal::Conflict),
            (DRAFT_REVISION_CHANGED, Refusal::Conflict),
            (PUBLICATION_REVISION_STALE, Refusal::Conflict),
            (SEQUENCE_CHANGED, Refusal::Conflict),
            (COMMAND_IDENTITY_REUSED, Refusal::Conflict),
            (REQUEST_IDENTITY_REUSED, Refusal::Conflict),
            (RUN_TERMINAL, Refusal::Conflict),
            (RUN_DEADLINE_ELAPSED, Refusal::Conflict),
            (MUTATION_RESOLUTION_STATE, Refusal::Conflict),
            (MUTATION_RESOLUTION_IMMUTABLE, Refusal::Conflict),
            (OPERATION_VERSION_STALE, Refusal::Conflict),
            (DELIVERY_LEGACY_PUBLICATION, Refusal::Conflict),
            (PR_REVIEW_AMBIGUOUS, Refusal::Conflict),
            (PR_NOT_OPEN, Refusal::Conflict),
            (OPERATION_VERSION_INVALID, Refusal::Invalid),
            (SCRIPT_AUTHORING_INVALID, Refusal::Invalid),
            (MUTATION_RESOLUTION_EVIDENCE, Refusal::Invalid),
            (PROJECT_NOT_ABSOLUTE, Refusal::Invalid),
            (INVALID_CURSOR, Refusal::Invalid),
            (COMMAND_NEEDS_IDENTITY, Refusal::Invalid),
            (DRAFT_NAME_INVALID, Refusal::Invalid),
            (DRAFT_TOO_LARGE, Refusal::Invalid),
            (STORY_ID_INVALID, Refusal::Invalid),
            (DELIVERY_KEY_INVALID, Refusal::Invalid),
            (DELIVERY_KEY_RESERVED, Refusal::Invalid),
            (CHILD_CROSS_PROJECT, Refusal::Invalid),
            (OPERATOR_WAIT_TYPED, Refusal::Invalid),
            (PR_URL_INVALID, Refusal::Invalid),
            (PR_REPOSITORY_MISMATCH, Refusal::Invalid),
            (RUN_FOREIGN_PROJECT, Refusal::Forbidden),
            (PUBLICATION_FOREIGN_PROJECT, Refusal::Forbidden),
            (OPERATOR_CONSENT_OWNER, Refusal::Forbidden),
            (ANSWER_AUTHORITY, Refusal::Forbidden),
            (NATIVE_CALLER_UNBOUND, Refusal::Forbidden),
        ] {
            assert_eq!(classify(text), Some(kind), "{text}");
            // The id suffix some refusals carry must not matter.
            assert_eq!(classify(&format!("{text}p:id@3")), Some(kind), "{text}");
        }
        // Only the script handler's policy errors are refusals when wrapped.
        assert_eq!(
            classify(&format!(
                "host handler host.script@1 refused: {SCRIPT_POLICY_INVALID} mutating script requires ownership"
            )),
            Some(Refusal::Invalid)
        );
        for fault in [
            "read neutral run identity: database is locked",
            "native catalog not installed",
            "native answer store differs from trusted binding",
            "native binding unavailable",
            "callback identity or invocation digest mismatch",
            "save neutral decision: disk full",
            "decode neutral publication p@1: eof",
            "host handler host.script@1 refused: disk full",
            "host handler host.model@1 refused: invalid: invalid script policy: inconsistent adapter state",
            "neutral run is terminal",
        ] {
            assert_eq!(classify(fault), None, "{fault}");
        }
    }

    // Catches: a reworded message changing the class, because only the code counts.
    #[test]
    fn classify_ignores_the_wording_after_the_code() {
        assert_eq!(
            classify("stale_revision: any wording at all"),
            Some(Refusal::Conflict)
        );
        assert_eq!(classify("not_found: plan p1"), Some(Refusal::NotFound));
        assert_eq!(classify("forbidden: whatever"), Some(Refusal::Forbidden));
        assert_eq!(classify("stale story revision"), None);
    }
}
