//! The form edits the existing per-machine role override, never a running snapshot.
use super::*;
use crate::bots::{Bot, BotError, BotInput};

pub(super) static EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Request {
    Read {
        bot_type: BotType,
    },
    Validate {
        bot_type: BotType,
        text: String,
    },
    Save {
        id: Option<String>,
        input: Box<BotInput>,
        text: String,
        expected_text: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Heading {
    name: &'static str,
    issue: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Document {
    text: String,
    default_text: &'static str,
    override_path: String,
    is_override: bool,
    differs_from_default: bool,
    headings: Vec<Heading>,
}

pub(super) fn headings(text: &str) -> Vec<Heading> {
    let normalized = text.replace("\r\n", "\n");
    HEADINGS
        .iter()
        .map(|&name| {
            let marker = format!("\n## {name}\n");
            let issue = match normalized.split_once(&marker) {
                None => Some("missing"),
                Some((_, section))
                    if section
                        .split(SECTION_END)
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .is_empty() =>
                {
                    Some("empty")
                }
                Some(_) => None,
            };
            Heading { name, issue }
        })
        .collect()
}

pub(super) fn validate(text: &str, path: &Path) -> Result<(), String> {
    for heading in headings(text) {
        if let Some(issue) = heading.issue {
            return Err(format!(
                "Engagement contract {} {} {}",
                path.display(),
                if issue == "missing" {
                    "is missing"
                } else {
                    "has an empty"
                },
                heading.name
            ));
        }
    }
    Ok(())
}

fn document(config: &Path, role: BotType, candidate: Option<String>) -> Result<Document, String> {
    let path = override_path(config, role);
    let saved = read_text(config, role)?;
    let text = candidate.unwrap_or(saved);
    Ok(Document {
        differs_from_default: text != default_text(role),
        headings: headings(&text),
        text,
        default_text: default_text(role),
        override_path: path.to_string_lossy().into_owned(),
        is_override: path.exists(),
    })
}

fn replace(path: &Path, text: Option<&str>) -> Result<(), String> {
    match text {
        Some(text) => {
            std::fs::create_dir_all(path.parent().ok_or("Missing contract folder")?)
                .map_err(|e| e.to_string())?;
            crate::fs::atomic_write(path, text.as_bytes())
        }
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// One transport-neutral action for read, validation and the form's single Save.
pub(crate) fn action(
    db: &Path,
    config: &Path,
    request: Request,
    now: i64,
) -> Result<serde_json::Value, BotError> {
    let _edit = EDIT.lock().map_err(crate::bots::store_error)?;
    match request {
        Request::Read { bot_type } => serde_json::to_value(
            document(config, bot_type, None).map_err(crate::bots::store_error)?,
        )
        .map_err(crate::bots::store_error),
        Request::Validate { bot_type, text } => serde_json::to_value(
            document(config, bot_type, Some(text)).map_err(crate::bots::store_error)?,
        )
        .map_err(crate::bots::store_error),
        Request::Save {
            id,
            input,
            text,
            expected_text,
        } => {
            input.validate()?;
            let path = override_path(config, input.bot_type);
            validate(&text, &path).map_err(|error| BotError::InvalidInput { error })?;
            let saved = read_text(config, input.bot_type).map_err(crate::bots::store_error)?;
            if saved != expected_text {
                return Err(BotError::InvalidInput { error: "The role contract changed while this form was open. Reopen the form before saving.".into() });
            }
            let previous = if path.exists() { Some(saved) } else { None };
            let next = if text == default_text(input.bot_type) {
                None
            } else {
                Some(text.as_str())
            };
            replace(&path, next).map_err(crate::bots::store_error)?;
            let result: Result<Bot, BotError> = match id {
                Some(id) => crate::bots::update_at(db, &id, *input, now),
                None => crate::bots::create_at(db, input.for_new_bot(), now),
            };
            match result {
                Ok(bot) => serde_json::to_value(bot).map_err(crate::bots::store_error),
                Err(error) => {
                    replace(&path, previous.as_deref()).map_err(|restore| {
                        crate::bots::store_error(format!(
                            "{error}; contract rollback failed: {restore}"
                        ))
                    })?;
                    Err(error)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
