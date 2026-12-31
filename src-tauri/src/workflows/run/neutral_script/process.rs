use super::*;
use crate::workflows::catalog::content_digest;
use crate::workflows::command::executor::{execution_path, local_environment, redact_captured};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

impl ScriptAdapter {
    /// Called once by the neutral owner after durable dispatch. This synchronous
    /// entry point belongs on the host's blocking worker, not a Tokio core thread.
    pub fn invoke(&self, effect: &NeutralEffect, workspace: &Path) -> ScriptObservation {
        match self.execute(effect, workspace) {
            Ok(observation) => observation,
            Err(reason) => ScriptObservation {
                effect: EffectObservation {
                    outcome: EffectOutcome::Completed {
                        result: NeutralResult::Failed { diagnostic: reason },
                    },
                    stopped: true,
                },
                stderr: String::new(),
            },
        }
    }

    fn execute(
        &self,
        effect: &NeutralEffect,
        workspace: &Path,
    ) -> Result<ScriptObservation, String> {
        let prepared = Self::prepare(&effect.invocation)?;
        if !effect.dispatched
            || !effect.approved()
            || effect.cancel_started
            || effect.preparation != prepared
            || effect.tool.is_some()
            || effect.key.digest != content_digest(&(&effect.invocation, &prepared))?
            || effect.key.fence != effect.invocation.fence
        {
            return Err("script invocation does not match the dispatched effect".into());
        }
        let (policy, invocation) =
            ScriptPolicy::resolve(&effect.invocation.descriptor, &effect.invocation.instance)?;
        let request = ScriptRequest {
            version: 1,
            identity: effect.key.clone(),
            config: effect
                .invocation
                .descriptor
                .config
                .resolve(&effect.invocation.instance.config, "script config")?,
            inputs: effect
                .invocation
                .descriptor
                .inputs
                .resolve(&effect.invocation.inputs, "script inputs")?,
            subject: effect
                .invocation
                .descriptor
                .subject
                .as_ref()
                .map(|schema| schema.resolve(effect.invocation.subject.as_ref()))
                .transpose()?
                .flatten(),
        };
        let input =
            serde_json::to_vec(&request).map_err(|e| format!("encode script request: {e}"))?;
        if input.len() > policy.input_bytes {
            return Err("script request exceeds input limit".into());
        }
        let mut values = BTreeMap::new();
        let mut secrets = BTreeMap::new();
        for (name, reference) in policy.environment_refs.iter().chain(&policy.secret_refs) {
            let value =
                std::env::var(reference).map_err(|_| "script environment reference unavailable")?;
            if value.is_empty() || value.len() > 16_384 {
                return Err("invalid script environment reference value".into());
            }
            if policy.secret_refs.contains_key(name) {
                secrets.insert(name.clone(), value.clone());
            }
            values.insert(name.clone(), value);
        }
        let argv = invocation.argv();
        let mut command = tuic_ipc::process::background_command(&argv[0]);
        local_environment(&mut command);
        if let Some(socket) = &self.instance_socket {
            command.env("TUIC_SOCKET", socket);
        }
        command
            .args(&argv[1..])
            .current_dir(workspace)
            .env("PATH", execution_path())
            .envs(&values)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        std::fs::create_dir_all(&self.input_directory)
            .map_err(|_| "create script input directory")?;
        let mut input_file = tempfile::NamedTempFile::new_in(&self.input_directory)
            .map_err(|_| "create script input transport")?;
        input_file
            .write_all(&input)
            .map_err(|_| "write script input transport")?;
        command.stdin(
            input_file
                .reopen()
                .map_err(|_| "open script input transport")?,
        );
        // Every script leaves a trace of its group: a rerun of a read-only script
        // and the release of a mutation's resources both need proof it stopped.
        let output = match super::super::check::execute_process_recording(
            command,
            Duration::from_secs(u64::from(policy.timeout_secs)),
            Some((self.runs_db.clone(), owner(effect))),
            true,
        ) {
            Ok(output) => output,
            Err(super::super::check::ProcessError::NotStarted(reason)) => {
                // This error proves that no process entered, even for mutations.
                return Ok(ScriptObservation {
                    effect: EffectObservation {
                        outcome: EffectOutcome::Completed {
                            result: NeutralResult::Failed { diagnostic: reason },
                        },
                        stopped: true,
                    },
                    stderr: String::new(),
                });
            }
            Err(super::super::check::ProcessError::Uncertain(diagnostic)) => {
                return Ok(ScriptObservation {
                    effect: EffectObservation {
                        outcome: EffectOutcome::Uncertain { diagnostic },
                        stopped: false,
                    },
                    stderr: String::new(),
                });
            }
        };
        // Keep the private stdin file alive through process-tree stop and reap.
        drop(input_file);
        let stderr = redact_captured(&output.stderr, &secrets);
        let result = (|| {
            if output.stdout.len() > policy.stdout_bytes
                || output.stderr.len() > policy.stderr_bytes
            {
                return Err("script output limit exceeded".to_owned());
            }
            if output.cancelled || output.exit_code != 0 {
                return Err(stopped_without_result(output.exit_code, &stderr));
            }
            let result = match &policy.output {
                OutputMode::Structured => {
                    std::str::from_utf8(&output.stdout)
                        .map_err(|_| "script protocol: stdout is not UTF-8")?;
                    let stdout = redact_captured(&output.stdout, &secrets);
                    serde_json::from_str::<ScriptResult>(&stdout).map_err(|e| {
                        format!("script protocol: required JSON result missing or invalid: {e}")
                    })?
                }
                OutputMode::ExitStatus { outcome } => ScriptResult {
                    version: 1,
                    identity: effect.key.clone(),
                    outcome: outcome.clone(),
                    data: BTreeMap::new(),
                    artifacts: BTreeMap::new(),
                },
            };
            validate_result(effect, &policy, &result)
        })();
        match result {
            Ok(completed) => Ok(ScriptObservation {
                effect: EffectObservation {
                    outcome: EffectOutcome::Completed { result: completed },
                    stopped: true,
                },
                stderr,
            }),
            Err(reason) => {
                let mut observation = failed(effect, reason, true);
                observation.stderr = stderr;
                Ok(observation)
            }
        }
    }
}

/// Characters of the script's own explanation kept in the diagnostic.
const MAX_EXPLANATION: usize = 2_000;
/// Characters of it in an attention item, which is also a phone push.
const MAX_SHORT_EXPLANATION: usize = 300;
const STOPPED: &str = "script stopped without successful result (exit ";

/// A script explains its stop at the end of stderr. The run keeps only this
/// diagnostic, so the explanation is part of it. A tool can print a secret that
/// the script does not declare, so the known patterns are redacted before the cut.
fn stopped_without_result(exit_code: i32, stderr: &str) -> String {
    let mut reason = format!("{STOPPED}{exit_code})");
    let stderr = crate::redaction::redact_secrets(stderr.trim());
    if !stderr.is_empty() {
        let skipped = stderr.chars().count().saturating_sub(MAX_EXPLANATION);
        reason.push_str(": ");
        reason.extend(stderr.chars().skip(skipped));
    }
    reason
}

/// The same diagnostic with only the end of the script's explanation, where the
/// script says why it stopped. Every other text stays whole.
pub(in crate::workflows::run) fn short_explanation(diagnostic: &str) -> String {
    let explanation = diagnostic
        .split_once(STOPPED)
        .and_then(|(_, rest)| rest.split_once(')'))
        .and_then(|(_, rest)| rest.strip_prefix(": "))
        .unwrap_or_default();
    let skipped = explanation
        .chars()
        .count()
        .saturating_sub(MAX_SHORT_EXPLANATION);
    if skipped == 0 {
        return diagnostic.to_owned();
    }
    let before = &diagnostic[..diagnostic.len() - explanation.len()];
    let end: String = explanation.chars().skip(skipped).collect();
    format!("{before}…{end}")
}
