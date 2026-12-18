//! Stored scheduler definitions. Schedule interpretation belongs to `schedule`.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutomationsConfig {
    pub version: u32,
    pub max_concurrent_runs: u32,
    pub definitions: Vec<AutomationDefinition>,
}

impl Default for AutomationsConfig {
    fn default() -> Self {
        Self {
            version: 1,
            max_concurrent_runs: 2,
            definitions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum AutomationTarget {
    #[default]
    Agent,
    Bot {
        id: String,
    },
    Workflow {
        publication: crate::workflows::neutral_publication::PublicationRef,
        #[serde(default)]
        inputs: std::collections::BTreeMap<String, serde_json::Value>,
        #[serde(default)]
        subject: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    },
}
impl AutomationTarget {
    pub fn is_agent(&self) -> bool {
        matches!(self, Self::Agent)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub run_config: String,
    #[serde(default, skip_serializing_if = "AutomationTarget::is_agent")]
    pub(crate) target: AutomationTarget,
    pub repository: String,
    pub workspace: Workspace,
    pub cron: String,
    /// One wall-clock occurrence in `timezone`; cron must be empty when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once_local: Option<chrono::NaiveDateTime>,
    /// Exact host-resolved relative occurrence, including the later side of a DST fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub timezone: String,
    pub enabled: bool,
    pub grace_secs: u64,
    pub overlap: Overlap,
    pub max_duration_secs: u64,
    /// Close only this run's session after positively confirmed completion.
    #[serde(default)]
    pub close_on_finish: bool,
    pub precheck: Option<Precheck>,
    /// Host-issued identity of the agent that created this definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_session: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Workspace {
    Existing,
    NewPerRun { base_branch: String },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Overlap {
    Skip,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Precheck {
    pub command: String,
    pub timeout_secs: u64,
    /// Opt in: place bounded stdout of a proceeding precheck before the prompt.
    #[serde(default)]
    pub inject_output: bool,
}

impl AutomationsConfig {
    /// Reject invalid disk state before any caller can overwrite it.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "Unsupported automations schema version: {}",
                self.version
            ));
        }
        if self.max_concurrent_runs == 0 {
            return Err("Automation concurrency must be greater than zero".into());
        }
        let mut ids = HashSet::new();
        for definition in &self.definitions {
            definition.validate()?;
            if !ids.insert(&definition.id) {
                return Err("Duplicate automation id in definitions".into());
            }
        }
        Ok(())
    }
}

impl AutomationDefinition {
    /// Validate storage and scheduling invariants without launching agents.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("id", &self.id),
            ("name", &self.name),
            ("repository", &self.repository),
            ("timezone", &self.timezone),
        ] {
            if value.trim().is_empty() {
                return Err(format!("Automation {name} must not be blank"));
            }
        }
        match &self.target {
            AutomationTarget::Agent if self.run_config.trim().is_empty() => {
                return Err("Automation run_config must not be blank".into());
            }
            AutomationTarget::Bot { id } if id.trim().is_empty() => {
                return Err("Automation bot id must not be blank".into());
            }
            AutomationTarget::Workflow { publication, .. } => {
                if publication.project != self.repository
                    || publication.id.trim().is_empty()
                    || publication.revision <= 0
                {
                    return Err(
                        "Automation workflow must name a publication in its repository".into(),
                    );
                }
                if self.workspace != Workspace::Existing {
                    return Err(
                        "Workflow targets manage their own workspaces; choose Existing".into(),
                    );
                }
            }
            _ => {}
        }
        if !matches!(self.target, AutomationTarget::Workflow { .. })
            && self.prompt.trim().is_empty()
        {
            return Err("Automation prompt must not be blank".into());
        }
        if !self.target.is_agent() && self.workspace != Workspace::Existing {
            return Err("Bot and workflow targets own their workspaces; choose Existing".into());
        }
        if matches!(self.target, AutomationTarget::Workflow { .. })
            && self
                .precheck
                .as_ref()
                .is_some_and(|check| check.inject_output)
        {
            return Err(
                "Workflow targets use structured inputs, not precheck prompt injection".into(),
            );
        }
        if !self.target.is_agent() && self.close_on_finish {
            return Err("Close on finish applies only to a newly launched agent".into());
        }
        if self.grace_secs == 0 || self.max_duration_secs == 0 {
            return Err("Automation grace and maximum duration must be greater than zero".into());
        }
        if let Workspace::NewPerRun { base_branch } = &self.workspace
            && base_branch.trim().is_empty()
        {
            return Err("Automation base branch must not be blank".into());
        }
        if let Some(precheck) = &self.precheck
            && (precheck.command.trim().is_empty() || precheck.timeout_secs == 0)
        {
            return Err("Automation precheck needs a command and positive timeout".into());
        }
        self.schedule()?;
        Ok(())
    }

    /// Resolve either cron or Once using the stored timezone.
    pub fn schedule(&self) -> Result<super::schedule::AutomationSchedule, String> {
        if let Some(instant) = self.once_at {
            if instant.timestamp_subsec_nanos() >= 1_000_000_000 {
                return Err("Automation Once does not support leap seconds".into());
            }
            let zone: chrono_tz::Tz = self
                .timezone
                .parse()
                .map_err(|_| "Invalid automation timezone")?;
            if !self.cron.is_empty()
                || self.once_local != Some(instant.with_timezone(&zone).naive_local())
            {
                return Err(
                    "Automation once_at must match once_local and timezone, without cron".into(),
                );
            }
            return Ok(super::schedule::AutomationSchedule::Once(instant));
        }
        super::schedule::AutomationSchedule::parse(&self.cron, &self.timezone, self.once_local)
    }

    /// Reject elapsed Once schedules only when creating or changing their occurrence.
    pub fn validate_schedule_at(&self, now: chrono::DateTime<chrono::Utc>) -> Result<(), String> {
        self.schedule()?.validate_creation(now)
    }
}
