//! Authoring captures a source snapshot, not a path to execute later.
use super::super::catalog::{
    ActivityDescriptor, DescriptorId, MAX_REUSABLE_SCRIPT_BYTES, ObjectSchema, SubjectSchema,
};
use super::super::command::Invocation;
use super::super::run::neutral_script::{ScriptPolicy, handler, script_descriptor};
use super::refusal::SCRIPT_AUTHORING_INVALID;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScriptSource {
    Text { text: String },
    File { path: String },
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScriptAuthoring {
    id: DescriptorId,
    purpose: String,
    program: String,
    source: ScriptSource,
    #[serde(default)]
    config: ObjectSchema,
    inputs: ObjectSchema,
    subject: Option<SubjectSchema>,
    outputs: ObjectSchema,
    outcomes: BTreeSet<String>,
    policy: ScriptPolicy,
}

fn invalid(reason: impl std::fmt::Display) -> String {
    format!("{SCRIPT_AUTHORING_INVALID} {reason}")
}

fn capture_file(project: &str, path: &str) -> Result<String, String> {
    let error =
        |reason: &dyn std::fmt::Display| invalid(format_args!("source.path {path:?}: {reason}"));
    if path.is_empty() || path.contains('\0') {
        return Err(error(&"expected a nonempty path without NUL"));
    }
    let resolved = crate::resolve_repo_file(project, path).map_err(|e| error(&e))?;
    if !resolved.metadata().map_err(|e| error(&e))?.is_file() {
        return Err(error(&"expected a regular file"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(resolved)
        .map_err(|e| error(&e))?
        .take(MAX_REUSABLE_SCRIPT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| error(&e))?;
    if bytes.len() > MAX_REUSABLE_SCRIPT_BYTES {
        return Err(error(&format_args!(
            "must not exceed {MAX_REUSABLE_SCRIPT_BYTES} bytes"
        )));
    }
    String::from_utf8(bytes).map_err(|_| error(&"expected UTF-8 text"))
}

impl ScriptAuthoring {
    pub(super) fn capture(self, project: &str) -> Result<ActivityDescriptor, String> {
        if self.config.fields.contains_key("script") {
            return Err(invalid("config.fields.script is reserved; use policy"));
        }
        let (field, script) = match self.source {
            ScriptSource::Text { text } => ("source.text", text),
            ScriptSource::File { path } => ("source.path file", capture_file(project, &path)?),
        };
        if script.is_empty() || script.len() > MAX_REUSABLE_SCRIPT_BYTES || script.contains('\0') {
            return Err(invalid(format_args!(
                "{field} must contain 1–{MAX_REUSABLE_SCRIPT_BYTES} UTF-8 bytes without NUL"
            )));
        }
        if self.program.trim().is_empty()
            || self.program.len() > MAX_REUSABLE_SCRIPT_BYTES
            || self.program.contains('\0')
        {
            return Err(invalid(format_args!(
                "program must be nonblank and at most {MAX_REUSABLE_SCRIPT_BYTES} UTF-8 bytes without NUL"
            )));
        }
        let invocation = Invocation::Shell {
            version: 1,
            program: self.program,
            script,
        };
        let descriptor = script_descriptor(
            ActivityDescriptor {
                id: self.id,
                purpose: self.purpose,
                handler: handler(),
                target: None,
                config: self.config,
                inputs: self.inputs,
                subject: self.subject,
                outputs: self.outputs,
                outcomes: self.outcomes,
                required_capabilities: BTreeSet::new(),
                execution_policies: BTreeSet::from(["local".into()]),
            },
            invocation.clone(),
            &self.policy,
        )
        .map_err(invalid)?;
        self.policy
            .validate_contract(&descriptor, &invocation)
            .map_err(invalid)?;
        Ok(descriptor)
    }
}
