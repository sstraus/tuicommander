//! The one table of per-adapter recovery rules.
//!
//! The ledger asks `rule(descriptor)`; it never names an adapter. A new adapter that
//! needs a non-default rule adds one row here (next to the handler constant it owns).
//! History of the rule, newest last (all on 2026-11/12 `run/neutral_effects.rs`):
//! `fd53db469c` rerun a read-only script automatically; `e831cc8a18` same day: revert,
//! ask the operator; `6d253ddb6c` ask again while the process group may still run;
//! `a2db76d016` bind each observation to its rerun generation; `b8d8088142` settle
//! lost workers without a question; `f5221fe0d1` ask per uncertain tool-less model
//! slot. Final rule: a read-only effect whose result is lost may be re-run by the
//! operator; every mutating effect keeps its uncertainty and reconciliation.
use crate::workflows::catalog::{ActivityDescriptor, ReusableTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rerun {
    /// The operator cannot re-run a lost original.
    Never,
    /// A read-only effect with a lost result may be re-run.
    ReadOnly,
    /// Only when the model may not have called tools (an empty tool policy).
    ReadOnlyWithoutModelTools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RecoveryRule {
    pub rerun: Rerun,
    /// The operator may prove that the original process is gone.
    pub process_stop_provable: bool,
    /// A recorded uncertainty is never relabelled by a later observation or by generic recovery.
    pub uncertainty_immutable: bool,
}

const DEFAULT: RecoveryRule = RecoveryRule {
    rerun: Rerun::Never,
    process_stop_provable: false,
    uncertainty_immutable: false,
};
/// Reusable script targets run as one local process the operator can reason about.
const SCRIPT_TARGET: RecoveryRule = RecoveryRule {
    rerun: Rerun::ReadOnly,
    process_stop_provable: true,
    uncertainty_immutable: false,
};

const ADAPTERS: &[(&str, RecoveryRule)] = &[
    (
        super::native_model::HANDLER,
        RecoveryRule {
            rerun: Rerun::ReadOnlyWithoutModelTools,
            ..DEFAULT
        },
    ),
    (
        super::native_issue_publication::HANDLER,
        RecoveryRule {
            uncertainty_immutable: true,
            ..DEFAULT
        },
    ),
];

#[cfg(test)]
thread_local! {
    /// Rows a test adds to prove the ledger reads the table and nothing else.
    pub(super) static TEST_ADAPTERS: std::cell::RefCell<Vec<(String, RecoveryRule)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn rule(descriptor: &ActivityDescriptor) -> RecoveryRule {
    if matches!(descriptor.target, Some(ReusableTarget::Script { .. })) {
        return SCRIPT_TARGET;
    }
    #[cfg(test)]
    if let Some(rule) = TEST_ADAPTERS.with(|rows| {
        rows.borrow()
            .iter()
            .find(|(name, _)| *name == descriptor.handler.name)
            .map(|(_, rule)| *rule)
    }) {
        return rule;
    }
    ADAPTERS
        .iter()
        .find(|(name, _)| *name == descriptor.handler.name)
        .map_or(DEFAULT, |(_, rule)| *rule)
}
