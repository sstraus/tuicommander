//! Typed execution port. TUIC owns graph successors; build-slot/rb own build admission.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Invocation {
    Argv {
        argv: Vec<String>,
    },
    /// Shell interpretation is an explicit, publication-pinned contract.
    Shell {
        program: String,
        script: String,
        version: u16,
    },
}

impl Invocation {
    pub(crate) fn argv(&self) -> Vec<String> {
        match self {
            Self::Argv { argv } => argv.clone(),
            Self::Shell {
                program, script, ..
            } => {
                let stem = std::path::Path::new(program)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let flags = match stem.as_str() {
                    "cmd" => vec!["/D", "/S", "/C"],
                    "powershell" | "pwsh" => vec!["-NoProfile", "-Command"],
                    _ => vec!["-c"],
                };
                std::iter::once(program.clone())
                    .chain(flags.into_iter().map(str::to_owned))
                    .chain(std::iter::once(script.clone()))
                    .collect()
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDefinition {
    pub invocation: Invocation,
    /// Environment variable name -> daemon environment reference; never a value.
    pub secret_refs: BTreeMap<String, String>,
    pub timeout_secs: u32,
}

impl CommandDefinition {
    pub fn validate(&self) -> Result<(), String> {
        let argv = self.invocation.argv();
        if argv.is_empty()
            || argv[0].is_empty()
            || argv.len() > 128
            || argv
                .iter()
                .any(|arg| arg.len() > 32_768 || arg.contains('\0'))
            || !(1..=86_400).contains(&self.timeout_secs)
            || self.secret_refs.len() > 32
        {
            return Err("invalid typed command contract".into());
        }
        match &self.invocation {
            Invocation::Shell {
                version,
                program,
                script,
            } if *version != 1 || program.is_empty() || script.is_empty() => {
                return Err("explicit shell requires version 1, program and script".into());
            }
            Invocation::Argv { argv }
                if argv.first().is_some_and(|s| {
                    matches!(
                        std::path::Path::new(s).file_stem().and_then(|s| s.to_str()),
                        Some("sh" | "bash" | "zsh" | "cmd" | "powershell" | "pwsh")
                    )
                }) =>
            {
                return Err(
                    "shell execution must use the explicit versioned shell invocation".into(),
                );
            }
            _ => {}
        }
        if self
            .secret_refs
            .iter()
            .any(|(name, reference)| !env_name(name) || !env_name(reference))
        {
            return Err("invalid secret environment reference".into());
        }
        Ok(())
    }
}

fn env_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(crate) mod executor;
