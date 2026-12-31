//! Keys the person saved for agents to use by name (story 3694-5446).
//!
//! Saving a key is the approval: every agent session can use it, in any command.
//! It lives in the system key store and is read there on every use, so a deleted
//! key stops at the next command. A store that cannot be read refuses the command;
//! it never falls back to another value.
use super::*;
use serde::{Deserializer, Serializer};

/// Serializes read-modify-write of one entry within this process.
static WRITE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A value that is wiped on drop and has no Debug output.
#[derive(Clone)]
pub(crate) struct SecretText(Zeroizing<String>);

impl Serialize for SecretText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for SecretText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|text| Self(Zeroizing::new(text)))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Source {
    Value {
        value: SecretText,
    },
    OnePassword {
        reference: String,
        account: Option<String>,
    },
}

impl Source {
    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Value { value } if valid_secret_value(&value.0) => Ok(()),
            Self::Value { .. } => Err("The value is empty or too long".into()),
            Self::OnePassword { reference, account } => {
                provider_op::validate(reference, account.as_deref())
                    .map_err(|_| "The 1Password reference or account is not valid".into())
            }
        }
    }

    /// The value for one command. Blocks on the password manager for a reference.
    pub(super) fn resolve(
        &self,
        provider: &dyn provider::SecretProvider,
    ) -> Result<Zeroizing<String>, provider::ProviderError> {
        match self {
            Self::Value { value } => Ok(value.0.clone()),
            Self::OnePassword { reference, account } => {
                provider.resolve(&provider::SecretRef::Op {
                    reference: reference.clone(),
                    account: account.clone(),
                })
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub source: Source,
    pub created_ms: i64,
    /// When the value or reference was last written.
    pub saved_ms: i64,
}

pub(super) type Entries = BTreeMap<String, Entry>;

/// Why a saved key was not used. The agent sees the status, never a cause that
/// could quote the store.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The store gave no document.
    Unreadable,
    /// The store answered, but one saved key cannot be parsed.
    Damaged,
    Missing(Vec<String>),
}

impl Refusal {
    pub(super) fn reply(&self, names: &[String]) -> serde_json::Value {
        match self {
            Self::Unreadable => unreadable(
                names,
                "The key store cannot be read: it is locked, refused access or its file is damaged. The command did not start. Unlock the store or allow access, then try again. The TUIC log names the reason.",
            ),
            Self::Damaged => unreadable(
                names,
                "The key store can be read, but a saved key in it is damaged. The command did not start. Trying again does not help. The TUIC log names the damaged key. Until it is repaired, request the values in a private form.",
            ),
            Self::Missing(missing) => {
                serde_json::json!({"names": names, "status": "missing", "missing": missing})
            }
        }
    }
}

fn unreadable(names: &[String], hint: &str) -> serde_json::Value {
    serde_json::json!({"names": names, "status": "vault_unreadable", "hint": hint})
}

/// Every saved key for the person who repairs them; `None` marks a damaged one.
pub(super) fn load_all() -> Result<BTreeMap<String, Option<Entry>>, Refusal> {
    let stored = crate::credentials::vault_keys().map_err(|error| {
        tracing::warn!(source = "secrets", %error, "Vault cannot be read");
        Refusal::Unreadable
    })?;
    Ok(stored
        .into_iter()
        .map(|(name, document)| {
            let document = Zeroizing::new(document);
            // A parser error can quote the document, so only the name is logged.
            let entry = serde_json::from_str(&document).ok();
            if entry.is_none() {
                tracing::warn!(source = "secrets", name, "Saved key is damaged");
            }
            (name, entry)
        })
        .collect())
}

/// Every saved key for an agent. One damaged entry makes the whole vault unreadable: a
/// key must not look absent when its document cannot be read.
pub(super) fn load() -> Result<Entries, Refusal> {
    load_all()?
        .into_iter()
        .map(|(name, entry)| entry.map(|entry| (name, entry)).ok_or(Refusal::Damaged))
        .collect()
}

/// The named entries, only when all exist.
pub(super) fn named(names: &[String]) -> Result<Entries, Refusal> {
    if names.is_empty() {
        return Ok(Entries::new());
    }
    let mut all = load()?;
    let missing: Vec<_> = names
        .iter()
        .filter(|name| !all.contains_key(*name))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(Refusal::Missing(missing));
    }
    all.retain(|name, _| names.contains(name));
    Ok(all)
}

/// The names an agent can use.
pub(super) fn list() -> serde_json::Value {
    match load() {
        Err(_) => serde_json::json!({"status": "vault_unreadable", "keys": []}),
        Ok(entries) => serde_json::json!({
            "status": "ok",
            "keys": entries
                .keys()
                .map(|name| serde_json::json!({"name": name}))
                .collect::<Vec<_>>(),
        }),
    }
}

fn save(name: &str, entry: &Entry) -> Result<(), String> {
    let document = Zeroizing::new(
        serde_json::to_string(entry).map_err(|_| "The key could not be encoded".to_string())?,
    );
    crate::credentials::set(crate::credentials::Credential::VaultKey(name), &document).map_err(
        |error| {
            tracing::warn!(source = "secrets", name, %error, "Saved key was not written");
            "The system key store refused the change".to_string()
        },
    )
}

/// One change the person makes in the private window. No other caller exists.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Change {
    Read,
    Add { name: String, source: Source },
    Replace { name: String, source: Source },
    Delete { name: String },
}

/// Apply one change; returns the name whose value changed, if any.
pub(super) fn apply(change: Change) -> Result<Option<String>, String> {
    let _guard = WRITE.lock();
    let now = crate::db::retention::now_ms();
    match change {
        Change::Read => Ok(None),
        Change::Add { name, source } => {
            if !valid_name(&name) || matches!(name.as_str(), "TUIC_SESSION" | "TUIC_PARENT") {
                return Err("The name must be a valid environment variable name".into());
            }
            source.validate()?;
            if load_all()
                .map_err(|_| "The vault cannot be read")?
                .contains_key(&name)
            {
                return Err("A key with this name already exists".into());
            }
            save(
                &name,
                &Entry {
                    source,
                    created_ms: now,
                    saved_ms: now,
                },
            )?;
            Ok(Some(name))
        }
        Change::Replace { name, source } => {
            source.validate()?;
            let replaced = load_all()
                .map_err(|_| "The vault cannot be read")?
                .remove(&name)
                .ok_or("This key no longer exists")?;
            save(
                &name,
                &Entry {
                    source,
                    // A damaged key lost its date.
                    created_ms: replaced.map_or(now, |entry| entry.created_ms),
                    saved_ms: now,
                },
            )?;
            Ok(Some(name))
        }
        Change::Delete { name } => {
            crate::credentials::delete(crate::credentials::Credential::VaultKey(&name)).map_err(
                |error| {
                    tracing::warn!(source = "secrets", name, %error, "Saved key was not deleted");
                    "The system key store refused the change".to_string()
                },
            )?;
            Ok(None)
        }
    }
}
