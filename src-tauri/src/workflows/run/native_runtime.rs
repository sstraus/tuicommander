//! Literal workflow runtime selection. Selecting an adapter is not launch authority.
use crate::acp::{AcpAgentDefinition, EgoAcpConfig};
use crate::acp_chat::ChatAgent;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum WorkflowRuntime {
    /// Keep the released executable/profile object readable without a migration.
    Ego {
        executable: PathBuf,
        profile: String,
    },
    Acp {
        agent: ChatAgent,
        definition: AcpAgentDefinition,
    },
}

impl WorkflowRuntime {
    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Ego {
                executable,
                profile,
            } => {
                if !executable.is_absolute() || profile.trim().is_empty() {
                    return Err(
                        "workflow runtime requires an absolute executable and exact profile".into(),
                    );
                }
            }
            Self::Acp { agent, definition } => {
                if *agent == ChatAgent::Ego {
                    return Err("ego workflow runtime uses executable and profile".into());
                }
                if !definition.executable.is_absolute()
                    || definition.args.iter().any(|arg| arg.contains('\0'))
                    || definition.env.iter().any(|(key, value)| {
                        key.is_empty() || key.contains(['=', '\0']) || value.contains('\0')
                    })
                {
                    return Err("workflow ACP runtime requires an absolute executable and literal arguments/environment".into());
                }
            }
        }
        Ok(())
    }

    /// Keep all existing mediated restrictions until an adapter can enforce them.
    pub(super) fn configured_model(&self, configured: &EgoAcpConfig) -> Result<(), String> {
        self.validate()?;
        match self {
            Self::Ego { executable, profile }
                if executable == &configured.executable && profile == &configured.profile => Ok(()),
            Self::Ego { .. } => Err("model instance cannot override configured runtime".into()),
            Self::Acp { .. } => Err("workflow ACP adapter model start is not enabled yet: mediated tool restrictions must be enforced before launch".into()),
        }
    }

    // DEFERRED (2026-12-30): enabling requires confirmed worker permission/sandbox
    // mapping and proof that the adapter enforces every requested limit.
    pub(super) fn refuse_worker_start(&self) -> Result<(), String> {
        self.validate()?;
        Err("workflow ACP worker start is not enabled yet: permission mode and sandbox must be enforced before launch".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Catches: a saved runtime silently becoming a different executable/profile.
    #[test]
    fn configured_model_runtime_is_exact_and_adapter_selection_grants_nothing() {
        let executable = std::env::current_exe().unwrap();
        let configured = EgoAcpConfig {
            executable: executable.clone(),
            profile: "workflow".into(),
            master_prompt: String::new(),
            ai_chat: false,
        };
        let saved: WorkflowRuntime = serde_json::from_value(json!({
            "executable": executable, "profile": "workflow"
        }))
        .unwrap();
        assert_eq!(saved.configured_model(&configured), Ok(()));
        let other: WorkflowRuntime = serde_json::from_value(json!({
            "executable": executable, "profile": "other"
        }))
        .unwrap();
        assert_eq!(
            other.configured_model(&configured),
            Err("model instance cannot override configured runtime".into())
        );
        let adapter: WorkflowRuntime = serde_json::from_value(json!({
            "agent": "claude", "definition": {"executable": executable}
        }))
        .unwrap();
        assert_eq!(adapter.refuse_worker_start(), Err("workflow ACP worker start is not enabled yet: permission mode and sandbox must be enforced before launch".into()));
        assert_eq!(adapter.configured_model(&configured), Err("workflow ACP adapter model start is not enabled yet: mediated tool restrictions must be enforced before launch".into()));

        // Catches: refusal after a dispatch claim leaving no launch receipt to stop.
        let (_root, _owner, execution, _) =
            super::super::neutral_execution_tests::fixture(1, false);
        let descriptor = crate::workflows::native_operation_catalog()
            .unwrap()
            .get(&crate::workflows::catalog::DescriptorId {
                namespace: "native".into(),
                name: "agent.worker".into(),
                version: 3,
            })
            .unwrap()
            .clone();
        let invocation = super::super::neutral_runtime::NeutralInvocation {
            fence: super::super::neutral_execution::NeutralAttemptFence {
                run: "not-started".into(),
                execution: "root".into(),
                activation: 1,
                attempt: 1,
                scope: None,
            },
            publication: execution.publication,
            instance: crate::workflows::catalog::ActivityInstance {
                descriptor: descriptor.id.clone(),
                config: Default::default(),
                execution_policy: "native".into(),
            },
            descriptor,
            inputs: serde_json::from_value(json!({
                "runtime": adapter,
                "workspace": {"reference":"workspace", "id":executable.parent().unwrap()},
                "prompt":"Analyze the source", "idle_ms":1000, "overall_ms":10000,
            }))
            .unwrap(),
            subject: None,
        };
        assert_eq!(super::super::native_worker::prepare(&invocation),
            Err("workflow ACP worker start is not enabled yet: permission mode and sandbox must be enforced before launch".into()));
    }
}
