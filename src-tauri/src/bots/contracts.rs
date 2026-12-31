//! Content-addressed engagement snapshots, not tool grants or bot lifecycle management.
use super::{BotType, list_at};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

const WORKERS: &str = "\n## Worker standing directives\n";
const SECTION_END: &str = "\n## ";

/// The session keeps this value even when an override changes on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContractBinding {
    pub bot_id: String,
    pub bot_type: BotType,
    pub version: String,
    pub worker: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LaunchContract {
    pub binding: ContractBinding,
    pub text: String,
}

impl LaunchContract {
    pub(crate) fn apply_acp(&self, spec: &mut crate::acp::LaunchSpec) {
        if let Some(at) = spec.args.iter().position(|arg| arg == "--append-system") {
            spec.args[at + 1].push_str("\n\n");
            spec.args[at + 1].push_str(&self.text);
        } else {
            spec.args
                .extend(["--append-system".into(), self.text.clone()]);
        }
    }

    pub(crate) fn record(&self, session: &mut crate::state::SessionState) {
        session.engagement_contract = Some(self.binding.clone());
    }
}

/// ACP bot workers inherit the process snapshot, not an edited override on disk.
pub(crate) fn pinned_for_peer(
    db_path: &Path,
    peer: &str,
) -> Result<Option<LaunchContract>, String> {
    use rusqlite::OptionalExtension;
    if !db_path.exists() {
        return Ok(None);
    }
    let saved: Option<String> = super::connect(db_path)
        .map_err(|error| error.to_string())?
        .query_row(
            "SELECT json_extract(r.launch_json, '$.engagement') FROM bot_runtime r JOIN bots b ON b.id=r.bot_id WHERE b.deleted_ms IS NULL AND (b.id=?1 OR json_extract(b.document_json, '$.currentSessionBinding')=?1)",
            [peer],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .flatten();
    saved
        .map(|json| {
            serde_json::from_str(&json)
                .map_err(|error| format!("Invalid pinned engagement contract: {error}"))
        })
        .transpose()
}

pub(crate) mod editor;
const HEADINGS: &[&str] = &[
    "Reads",
    "May do",
    "Talks to",
    "Wakes on",
    "Standing directives",
    "Worker standing directives",
];
fn default_text(bot_type: BotType) -> &'static str {
    match bot_type {
        BotType::Orchestrator => {
            include_str!("../../engagement-contracts/orchestrator-contract.md")
        }
        BotType::Architect => include_str!("../../engagement-contracts/architect-contract.md"),
    }
}
fn override_path(config_dir: &Path, bot_type: BotType) -> std::path::PathBuf {
    config_dir
        .join("engagement-contracts")
        .join(format!("{}.md", bot_type.as_str()))
}
fn read_text(config_dir: &Path, bot_type: BotType) -> Result<String, String> {
    let path = override_path(config_dir, bot_type);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(default_text(bot_type).into())
        }
        Err(error) => Err(format!(
            "Cannot read engagement contract {}: {error}",
            path.display()
        )),
    }
}
fn load(config_dir: &Path, bot_type: BotType) -> Result<(String, String), String> {
    let _edit = editor::EDIT.lock().map_err(|error| error.to_string())?;
    let text = read_text(config_dir, bot_type)?;
    editor::validate(&text, &override_path(config_dir, bot_type))?;
    let version = format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())));
    Ok((version, text.replace("\r\n", "\n")))
}

/// Lifecycle launches use the durable bot id before ACP allocates a session id.
/// Workers derive their type from the parent's recorded binding, never from a prompt,
/// name, caller-controlled environment, or a stale version supplied in BotInput.
/// Every new launch re-reads the override; existing sessions retain their snapshot.
pub(crate) fn for_launch(
    db_path: &Path,
    config_dir: &Path,
    session_id: &str,
    parent: Option<&ContractBinding>,
) -> Result<Option<LaunchContract>, String> {
    let bot = if db_path.exists() {
        let bots = list_at(db_path, false).map_err(|error| {
            format!(
                "Cannot resolve bot engagement: {}",
                serde_json::to_string(&error).unwrap_or_default()
            )
        })?;
        let mut matches = bots.into_iter().filter(|bot| {
            bot.id == session_id
                || bot.definition.current_session_binding.as_deref() == Some(session_id)
        });
        let bot = matches.next();
        if matches.next().is_some() {
            return Err("Session is bound to more than one bot; engagement is ambiguous".into());
        }
        bot
    } else {
        None
    };
    let (bot_id, bot_type, worker, notes, boundary) = match bot {
        Some(bot) => (
            bot.id,
            bot.definition.bot_type,
            false,
            Some(bot.definition.notes_folder),
            Some(bot.definition.boundary),
        ),
        None => match parent {
            Some(parent) => (parent.bot_id.clone(), parent.bot_type, true, None, None),
            None => return Ok(None),
        },
    };
    let pinned = if worker {
        pinned_for_peer(db_path, &bot_id)?
    } else {
        None
    };
    let (version, document) = match pinned {
        Some(pinned) => {
            if parent.is_some_and(|parent| parent.version != pinned.binding.version) {
                return Err("Worker engagement does not match the parent's pinned contract".into());
            }
            (pinned.binding.version, pinned.text)
        }
        None => load(config_dir, bot_type)?,
    };
    let body = if worker {
        document
            .split_once(WORKERS)
            .ok_or("Missing worker directives")?
            .1
            .split(SECTION_END)
            .next()
            .unwrap_or_default()
    } else {
        document.as_str()
    };
    let mut text = format!(
        "## TUIC engagement contract\n\nContract: {} · {version} · {}\n\n{body}",
        bot_type.as_str(),
        if worker { "generic worker" } else { "bot" }
    );
    if let Some(notes) = notes {
        text.push_str(&format!("\nConfigured notes folder: {notes}\n"));
    }
    if let Some(boundary) = boundary.filter(|value| !value.trim().is_empty()) {
        text.push_str(&format!("\nConfigured boundary: {boundary}\n"));
    }
    Ok(Some(LaunchContract {
        binding: ContractBinding {
            bot_id,
            bot_type,
            version,
            worker,
        },
        text,
    }))
}

#[cfg(test)]
mod tests;

/// Generic handoffs identify the current worker directives without assigning a bot role.
pub(crate) fn current_worker_version() -> Result<String, String> {
    load(&crate::config::config_dir(), BotType::Orchestrator).map(|(version, _)| version)
}
