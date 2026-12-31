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
pub(crate) const DELIVERY_VERIFICATION_REQUIRED: &str = refusal_text!(
    "delivery_verification_required",
    "Set verify_command to the project test command. It runs in a clean checkout and must install its dependencies, for example [\"sh\",\"-c\",\"pnpm install --frozen-lockfile && pnpm test\"]. Then retry. Delivery without tests is a decision of the user, and the app has no control for it. If the user asks for it: after the first installation, set verification_policy to opt_out in the verify step of the delivery-attempt subflow with clone_publication, update_draft, publish and save_subflow, then use the new version in the root draft and publish it."
);
pub(crate) const DELIVERY_VERIFICATION_MISMATCH: &str = refusal_text!(
    "conflict",
    "verify_command differs from the selected delivery verification policy; omit it to use the pinned policy, or ask the Owner to change Tests and select Save in the story Delivery workflow section, then start a new request."
);
pub(crate) const DELIVERY_LEGACY_PUBLICATION: &str = refusal_text!(
    "conflict",
    "legacy delivery publication does not pin the current candidate scripts; ask the Owner to use \"Run delivery workflow\" to update the installation, then allow the new revision"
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
pub(crate) const BOT_RUN_FOREIGN: &str = refusal_text!(
    "forbidden",
    "a bot can end or settle only a run that it started itself. Tell the user which run it is; the Owner can cancel it"
);
/// The run id follows.
pub(crate) const BOT_DELIVERY_WITHDRAWN: &str = refusal_text!(
    "forbidden",
    "the user does not allow the current delivery revision of this project, so you can no longer stop or settle this delivery; if it runs, its work goes on. Only the user can change this. Tell the user at once: select Stories > Delivery workflow > Allow, then ask you again. Run: "
);

/// `None` means a fault: the caller did nothing wrong that this action can name.
pub(crate) fn classify(error: &str) -> Option<Refusal> {
    use crate::error_code::ErrorCode;
    match ErrorCode::parse_refusal(error)? {
        ErrorCode::NotFound => Some(Refusal::NotFound),
        ErrorCode::StaleRevision | ErrorCode::Conflict => Some(Refusal::Conflict),
        ErrorCode::Invalid | ErrorCode::DeliveryVerificationRequired => Some(Refusal::Invalid),
        ErrorCode::Forbidden | ErrorCode::CallerUnbound => Some(Refusal::Forbidden),
        _ => None,
    }
}

pub(crate) const DELIVERY_LIMIT_OWNER: &str = refusal_text!(
    "forbidden",
    "only Owner can set or withdraw a delivery limit"
);
pub(crate) const RUN_DISMISS_OWNER: &str =
    refusal_text!("forbidden", "only Owner can dismiss an ended run");
pub(crate) const RUN_NOT_ENDED: &str = refusal_text!("conflict", "the run has not ended");
pub(crate) const DELIVERY_BOT_REQUIRED: &str =
    refusal_text!("conflict", "an active Orchestrator is required");
pub(crate) const DELIVERY_LIMIT_DENIED: &str = refusal_text!(
    "forbidden",
    "Owner must allow this project and published revision. One Needs you item asks the Owner; do not ask again. Mail wakes you after the Owner allows it. Do not give this story to a direct worker unless the user agrees."
);
/// For a bot start: "Run delivery workflow" would add a second run of the story.
pub(crate) const DELIVERY_SCRIPTS_OUTDATED: &str = refusal_text!(
    "conflict",
    "the allowed revision has older delivery scripts. One Needs you item tells the Owner how to update and allow them; do not ask again. Mail wakes you after the Owner allows the new revision. Do not give this story to a direct worker unless the user agrees."
);
pub(crate) const DELIVERY_ORCHESTRATOR_ONLY: &str = refusal_text!(
    "forbidden",
    "only the active Orchestrator bot can start story delivery"
);
pub(crate) const DELIVERY_RUN_SUPERSEDED: &str = refusal_text!(
    "conflict",
    "the run of this key uses an earlier revision than the allowed one and cannot resume. Tell the user. If that run is still running, cancel it. Then use a new key to start the allowed revision"
);
/// The run id and its key follow.
pub(crate) const DELIVERY_ACTIVE: &str = refusal_text!(
    "conflict",
    "a delivery of this story is still running, so a new key cannot start another one. Use the key of that run to read or resume it. Run: "
);
/// The run id and its key follow.
pub(crate) const DELIVERY_DONE: &str = refusal_text!(
    "conflict",
    "this story is already delivered and did not change after that, so a new key cannot deliver it again. Read the result with delivery_runs and tell the user. Run: "
);
pub(crate) const DELIVERY_TARGET_INVALID: &str = refusal_text!(
    "invalid",
    "the target branch must be an existing local branch of the project"
);
pub(crate) const DELIVERY_PUBLISH_FIRST: &str = refusal_text!(
    "conflict",
    "allow the story delivery of this project before its publication to GitHub"
);
pub(crate) const DELIVERY_PUBLISH_TARGET: &str = refusal_text!(
    "conflict",
    "a delivery merges into a local branch or opens a pull request, not both. Remove one of the two settings"
);
/// The reason follows.
pub(crate) const DELIVERY_PUBLISH_UNAVAILABLE: &str = refusal_text!(
    "conflict",
    "this delivery must open a pull request, but the project cannot publish"
);
pub(crate) const DELIVERY_CORRECTION_BOT: &str = refusal_text!(
    "conflict",
    "only the Orchestrator can correct a pull request, in a project where the Owner allows its publication"
);
pub(crate) const DELIVERY_REVIEW_STALE: &str = refusal_text!(
    "conflict",
    "the review workflow changed. Read its current revision and allow it again"
);
pub(crate) const BOT_REVIEW_DENIED: &str = refusal_text!(
    "forbidden",
    "the Owner must let the Orchestrator review and merge in this project and choose the review workflow. Tell the user"
);
/// The run id follows.
pub(crate) const BOT_REVIEW_REJECTED: &str = refusal_text!(
    "conflict",
    "a review already asked for changes at this head. Correct the pull request first; the new head gets a new review. Run: "
);
pub(crate) const DELIVERY_STEPS_INVALID: &str =
    refusal_text!("invalid", "only shipped delivery steps can be allowed");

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
            (DELIVERY_ACTIVE, Refusal::Conflict),
            (DELIVERY_DONE, Refusal::Conflict),
            (DELIVERY_PUBLISH_FIRST, Refusal::Conflict),
            (DELIVERY_PUBLISH_TARGET, Refusal::Conflict),
            (DELIVERY_PUBLISH_UNAVAILABLE, Refusal::Conflict),
            (DELIVERY_CORRECTION_BOT, Refusal::Conflict),
            (DELIVERY_REVIEW_STALE, Refusal::Conflict),
            (BOT_REVIEW_DENIED, Refusal::Forbidden),
            (BOT_REVIEW_REJECTED, Refusal::Conflict),
            (DELIVERY_VERIFICATION_MISMATCH, Refusal::Conflict),
            (DELIVERY_VERIFICATION_REQUIRED, Refusal::Invalid),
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
            (BOT_RUN_FOREIGN, Refusal::Forbidden),
            (BOT_DELIVERY_WITHDRAWN, Refusal::Forbidden),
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
