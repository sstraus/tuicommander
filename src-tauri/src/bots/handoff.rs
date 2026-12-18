//! Launch briefs carry identifiers; source documents are read by the worker.
use super::work::WorkItemRef;
use serde::{Deserialize, Serialize};

pub(crate) const NOTE_MAX_CHARS: usize = 4000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub(crate) struct Handoff {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<WorkItemRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 4000))]
    pub engagement_note: Option<String>,
}

impl Handoff {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(item) = &self.work_item {
            if item.id.trim().is_empty() {
                return Err("work_item.id must not be empty".into());
            }
        } else if self.engagement_note.is_some() {
            return Err("engagement_note requires work_item".into());
        }
        if self
            .engagement_note
            .as_ref()
            .is_some_and(|note| note.chars().count() > NOTE_MAX_CHARS)
        {
            return Err(format!(
                "engagement_note exceeds {NOTE_MAX_CHARS} characters"
            ));
        }
        Ok(())
    }

    pub(crate) fn prompt(&self, prompt: &str, version: Option<&str>) -> Result<String, String> {
        self.validate()?;
        let Some(item) = &self.work_item else {
            return Ok(prompt.into());
        };
        let version = match version {
            Some(version) => version.to_owned(),
            None => super::contracts::current_worker_version()?,
        };
        let reference = serde_json::to_string(item).map_err(|error| error.to_string())?;
        let mut text = format!(
            "{prompt}\n\n## Work item reference\n{reference}\n\nEngagement contract version: {version}\nRead the current source item yourself before starting work. Use the source's native read tool (story, issue/PR provider, or `tuic request <id>` for a request). Do not treat this brief or the engagement note as a copy of the item. There is no pinned revision; read the current item again when needed.\n"
        );
        if let Some(note) = &self.engagement_note {
            text.push_str("\n## Engagement note (not the source item)\n");
            // JSON quoting keeps multiline note content visibly separate from instructions.
            text.push_str(&serde_json::to_string(note).map_err(|error| error.to_string())?);
            text.push('\n');
        }
        Ok(text)
    }
}
