//! Read-only health and repair projections shared by desktop and HTTP clients.
use super::run::{AutomationRun, RunCause, RunStatus};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Health {
    Attention,
    Overdue,
    Healthy,
    Paused,
}

pub(crate) fn health(
    enabled: bool,
    profile_error: bool,
    last: Option<RunStatus>,
    has_upcoming: bool,
) -> Health {
    if profile_error
        || matches!(
            last,
            Some(
                RunStatus::Failed
                    | RunStatus::TimedOut
                    | RunStatus::Interrupted
                    | RunStatus::Unknown
                    | RunStatus::NeedsYou
            )
        )
    {
        Health::Attention
    } else if !enabled {
        Health::Paused
    } else if matches!(
        last,
        Some(RunStatus::SkippedExpired | RunStatus::SkippedMissed)
    ) || (!has_upcoming && last != Some(RunStatus::Completed))
    {
        Health::Overdue
    } else {
        Health::Healthy
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct RunPresentation {
    pub cause: &'static str,
    pub fix: Option<&'static str>,
    pub definition_available: bool,
}

pub(crate) fn run(run: &AutomationRun, definition_available: bool) -> RunPresentation {
    for_status(
        run.status,
        run.session_id.is_some() || run.task_id.is_some(),
        definition_available,
        run.cause_code,
    )
}

pub(crate) fn for_status(
    status: RunStatus,
    has_started: bool,
    definition_available: bool,
    cause_code: Option<RunCause>,
) -> RunPresentation {
    let code = cause_code.or_else(|| RunCause::for_status(status));
    let (cause, fix) = match code {
        Some(RunCause::RunConfig) => (
            "The run could not start because its saved run configuration was unavailable. Review the configuration before retrying.",
            Some("run_config"),
        ),
        Some(RunCause::Repository) => (
            "The repository or run workspace could not be opened. Review the repository and workspace settings.",
            Some("repository"),
        ),
        Some(RunCause::Duration) => ("The run exceeded its maximum duration.", Some("duration")),
        Some(RunCause::Precheck) => (
            "The prerequisite check did not pass, so the agent was not started.",
            Some("precheck"),
        ),
        Some(RunCause::Schedule) => (
            "The scheduled time passed outside the catch-up window.",
            Some("schedule"),
        ),
        Some(RunCause::Execution) => match status {
            RunStatus::Failed if !has_started => (
                "The agent could not start. Open the saved error to identify the launch problem.",
                Some("output"),
            ),
            RunStatus::Failed => (
                "The run failed. Open its saved output to investigate.",
                Some("output"),
            ),
            RunStatus::Interrupted => {
                ("The run was interrupted before completion.", Some("output"))
            }
            RunStatus::Unknown => (
                "Completion could not be verified. Check the saved output before retrying.",
                Some("output"),
            ),
            _ => (
                "The run failed. Open its saved output to investigate.",
                Some("output"),
            ),
        },
        None if status == RunStatus::NeedsYou => {
            ("The agent is waiting for your input.", Some("session"))
        }
        None => ("", None),
    };
    RunPresentation {
        cause,
        fix: if definition_available { fix } else { None },
        definition_available,
    }
}
