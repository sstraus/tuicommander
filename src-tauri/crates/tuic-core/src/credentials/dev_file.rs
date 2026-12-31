//! The development credential format has one owner. Only ciphertext reaches staging files.

use super::Vault;
use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"TUICDEV\x01";
const SALT_LEN: usize = 32;
const HEADER_LEN: usize = MAGIC.len() + SALT_LEN + aead::NONCE_LEN;
const CONTEXT: &[u8] = b"it.straus.tuicommander/dev-credentials/v1";
const UNREADABLE: &str = "Cannot decrypt development credentials (wrong machine or damaged file). Keys must be entered again. Stop this development instance, delete its credentials.enc and any legacy credentials.json, restart, and re-enter its keys. The existing file was not replaced.";

pub(super) fn file_path(home: &Path, instance: Option<&str>) -> PathBuf {
    let mut dir = home.join(".tuicommander-dev");
    if let Some(id) = instance {
        dir = dir.join("instances").join(id);
    }
    dir.join("credentials.enc")
}

/// The lock protects each file access and one-time conversion across processes.
/// The encrypted filename is distinct so older builds cannot replace its contents.
pub(super) fn access<T>(
    path: &Path,
    machine: &str,
    action: impl FnOnce(&mut Vault) -> Result<(T, bool), String>,
) -> Result<T, String> {
    if machine.trim().is_empty() {
        return Err("Cannot read stable machine identifier for development credentials; no plaintext fallback".into());
    }
    let parent = path
        .parent()
        .ok_or("Development credential directory is missing")?;
    fs::create_dir_all(parent).map_err(|_| "Cannot create development credential directory")?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(path.with_extension("lock"))
        .map_err(|_| "Cannot open development credential lock")?;
    lock.lock()
        .map_err(|_| "Cannot lock development credentials")?;
    let legacy_path = path.with_extension("json");
    let (plaintext, migrating) = match read_optional(path)? {
        Some(bytes) => (decrypt(&bytes, machine)?, false),
        None => match read_optional(&legacy_path)? {
            Some(bytes) => (bytes, true),
            None => (b"{}".to_vec(), false),
        },
    };
    let mut vault: Vault = serde_json::from_slice(&plaintext).map_err(|_| UNREADABLE)?;
    let (result, changed) = action(&mut vault)?;
    if migrating || changed {
        let next = if changed {
            serde_json::to_vec(&vault).map_err(|_| "Cannot encode development credentials")?
        } else {
            plaintext
        };
        let staged = stage(parent, &next, machine)?;
        // Verify conversion before removing its plaintext source.
        if migrating {
            let written = fs::read(staged.path())
                .map_err(|_| "Cannot verify staged development credentials")?;
            if decrypt(&written, machine)? != next {
                return Err(
                    "Development credential conversion verification failed; original retained"
                        .into(),
                );
            }
        }
        staged.persist(path).map_err(
            |_| "Cannot replace development credentials; retry after fixing directory access",
        )?;
    }
    if migrating {
        match fs::remove_file(&legacy_path) {
            Ok(()) => {},
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(_) => return Err("Encrypted development credentials are saved, but legacy credentials.json could not be removed".into()),
        }
    } else if legacy_path.exists() {
        static WARNING: std::sync::Once = std::sync::Once::new();
        WARNING.call_once(|| tracing::warn!(
            source = "credentials",
            "Ignoring legacy development credentials.json because credentials.enc already exists"
        ));
    }
    Ok(result)
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Cannot read development credentials; existing file was not replaced".into()),
    }
}

fn key(machine: &str, salt: &[u8]) -> Result<aead::LessSafeKey, String> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(machine.as_bytes());
    let info = [CONTEXT];
    let okm = prk
        .expand(&info, &aead::AES_256_GCM)
        .map_err(|_| "Cannot derive development credential key")?;
    Ok(aead::LessSafeKey::new(aead::UnboundKey::from(okm)))
}

fn encrypt(plaintext: &[u8], machine: &str) -> Result<Vec<u8>, String> {
    let rng = SystemRandom::new();
    let mut salt = [0; SALT_LEN];
    let mut nonce = [0; aead::NONCE_LEN];
    rng.fill(&mut salt)
        .and_then(|()| rng.fill(&mut nonce))
        .map_err(|_| "Cannot obtain randomness for development credentials")?;
    let mut header = Vec::from(MAGIC.as_slice());
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce);
    let mut ciphertext = plaintext.to_vec();
    key(machine, &salt)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(&header),
            &mut ciphertext,
        )
        .map_err(|_| "Cannot encrypt development credentials")?;
    header.extend_from_slice(&ciphertext);
    Ok(header)
}

fn decrypt(bytes: &[u8], machine: &str) -> Result<Vec<u8>, String> {
    if bytes.len() < HEADER_LEN + aead::AES_256_GCM.tag_len() || !bytes.starts_with(MAGIC) {
        return Err(UNREADABLE.into());
    }
    let nonce = aead::Nonce::try_assume_unique_for_key(&bytes[MAGIC.len() + SALT_LEN..HEADER_LEN])
        .map_err(|_| UNREADABLE)?;
    let mut ciphertext = bytes[HEADER_LEN..].to_vec();
    let key = key(machine, &bytes[MAGIC.len()..MAGIC.len() + SALT_LEN])?;
    let plaintext = key
        .open_in_place(
            nonce,
            aead::Aad::from(&bytes[..HEADER_LEN]),
            &mut ciphertext,
        )
        .map_err(|_| UNREADABLE)?;
    Ok(plaintext.to_vec())
}

fn stage(
    parent: &Path,
    plaintext: &[u8],
    machine: &str,
) -> Result<tempfile::NamedTempFile, String> {
    let encrypted = encrypt(plaintext, machine)?;
    let mut file = tempfile::Builder::new()
        .prefix(".credentials-")
        .tempfile_in(parent)
        .map_err(|_| "Cannot stage encrypted development credentials")?;
    file.write_all(&encrypted)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "Cannot write encrypted development credentials")?;
    Ok(file)
}

pub(super) fn machine_id() -> Result<String, String> {
    let id = platform_machine_id().filter(|id| {
        let hex: String = id.chars().filter(|c| *c != '-').collect();
        hex.len() == 32
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && hex.bytes().any(|b| b != b'0')
    });
    id.map(|id| id.trim().to_ascii_lowercase()).ok_or_else(||
        "Cannot read stable machine identifier for development credentials; no plaintext fallback".into())
}

#[cfg(target_os = "macos")]
fn platform_machine_id() -> Option<String> {
    let output = tuic_ipc::process::background_command("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()?
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "\"IOPlatformUUID\"").then(|| value.trim().trim_matches('"').to_owned())
        })
}

#[cfg(target_os = "linux")]
fn platform_machine_id() -> Option<String> {
    fs::read_to_string("/etc/machine-id")
        .ok()
        .map(|id| id.trim().to_owned())
}

#[cfg(target_os = "windows")]
fn platform_machine_id() -> Option<String> {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
    };
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Cryptography",
            KEY_READ | KEY_WOW64_64KEY,
        )
        .ok()?
        .get_value::<String, _>("MachineGuid")
        .ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_machine_id() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINE: &str = "invented-machine-a";
    const LEGACY: &[u8] = br#"{"tuicommander/vault":"{\"vault/alpha\":\"invented-vault-value\"}","legacy/api-key":"invented-legacy-value","unknown/future":"invented-future-value","empty":""}"#;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap()
    }

    fn read(path: &Path, machine: &str) -> Result<Vault, String> {
        access(path, machine, |map| Ok((map.clone(), false)))
    }

    // Catches: conversion dropping unknown/legacy entries or leaving plaintext on disk.
    #[test]
    fn conversion_preserves_all_entries_and_only_ciphertext_reaches_disk() {
        let dir = temp();
        let path = dir.path().join("credentials.enc");
        let legacy = path.with_extension("json");
        assert_eq!(read(&path, MACHINE).unwrap(), Vault::new());
        assert!(!path.exists());
        fs::write(&legacy, LEGACY).unwrap();
        let expected: Vault = serde_json::from_slice(LEGACY).unwrap();
        assert_eq!(read(&path, MACHINE).unwrap(), expected);
        assert!(!legacy.exists());
        assert_eq!(decrypt(&fs::read(&path).unwrap(), MACHINE).unwrap(), LEGACY);
        assert_eq!(read(&path, MACHINE).unwrap(), expected);
        for entry in fs::read_dir(dir.path()).unwrap() {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            for value in [
                b"invented-vault-value".as_slice(),
                b"invented-legacy-value",
                b"invented-future-value",
            ] {
                assert!(!bytes.windows(value.len()).any(|window| window == value));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // A pre-encryption build recreates only its JSON file. It cannot erase
        // the encrypted store. New-build access never reads or deletes that copy.
        let encrypted = fs::read(&path).unwrap();
        let older_build = br#"{"old/only":"invented-old-build-value"}"#;
        fs::write(&legacy, older_build).unwrap();
        assert_eq!(fs::read(&path).unwrap(), encrypted);
        assert_eq!(read(&path, MACHINE).unwrap(), expected);
        assert_eq!(fs::read(&legacy).unwrap(), older_build);

        // A later writer keeps every existing entry and generates a new salt and nonce.
        let before = fs::read(&path).unwrap();
        access(&path, MACHINE, |map| {
            map.insert("new/key".into(), "invented-new-value".into());
            Ok(((), true))
        })
        .unwrap();
        let after = fs::read(&path).unwrap();
        assert_ne!(&before[8..40], &after[8..40]);
        assert_ne!(&before[40..52], &after[40..52]);
        let mut next = expected;
        next.insert("new/key".into(), "invented-new-value".into());
        assert_eq!(read(&path, MACHINE).unwrap(), next);
        access(&path, MACHINE, |map| {
            map.remove("new/key");
            Ok(((), true))
        })
        .unwrap();
        next.remove("new/key");
        assert_eq!(read(&path, MACHINE).unwrap(), next);
    }

    // Catches: an interrupted pre-rename conversion making the next start lose credentials.
    #[test]
    fn interrupted_conversion_can_retry_without_plaintext_staging() {
        let dir = temp();
        let path = dir.path().join("credentials.enc");
        let legacy = path.with_extension("json");
        fs::write(&legacy, LEGACY).unwrap();
        let staged = stage(dir.path(), LEGACY, MACHINE).unwrap();
        let (_, abandoned) = staged.keep().unwrap();
        assert_eq!(fs::read(&legacy).unwrap(), LEGACY);
        assert_eq!(
            decrypt(&fs::read(&abandoned).unwrap(), MACHINE).unwrap(),
            LEGACY
        );
        assert_eq!(
            read(&path, MACHINE).unwrap(),
            serde_json::from_slice::<Vault>(LEGACY).unwrap()
        );
        assert!(!legacy.exists());
        // A crash after encrypted persist can leave the plaintext source. It
        // cannot be distinguished from an older build's file: never read/delete it.
        fs::write(&legacy, LEGACY).unwrap();
        assert_eq!(
            read(&path, MACHINE).unwrap(),
            serde_json::from_slice::<Vault>(LEGACY).unwrap()
        );
        assert_eq!(fs::read(&legacy).unwrap(), LEGACY);
    }

    // Catches: wrong-machine, damaged or unreadable files being treated as an empty vault.
    #[test]
    fn unreadable_credentials_fail_without_overwrite_or_secret_in_error() {
        let dir = temp();
        let path = dir.path().join("credentials.enc");
        let legacy = path.with_extension("json");
        fs::write(&legacy, LEGACY).unwrap();
        read(&path, MACHINE).unwrap();
        let original = fs::read(&path).unwrap();
        let mut damaged = original.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let mut wrong_header = original.clone();
        wrong_header[0] ^= 1;
        for (bytes, machine) in [
            (original.clone(), "invented-machine-b"),
            (damaged, MACHINE),
            (wrong_header, MACHINE),
            (original[..20].to_vec(), MACHINE),
            (b"{broken-json".to_vec(), MACHINE),
        ] {
            fs::write(&path, &bytes).unwrap();
            fs::write(&legacy, LEGACY).unwrap();
            let error = access(&path, machine, |map| {
                map.clear();
                Ok(((), true))
            })
            .unwrap_err();
            assert_eq!(error, UNREADABLE);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::read(&legacy).unwrap(), LEGACY);
        }
        fs::write(&path, &original).unwrap();
        assert_eq!(
            read(&path, "").unwrap_err(),
            "Cannot read stable machine identifier for development credentials; no plaintext fallback"
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::remove_file(&path).unwrap();
        fs::write(&legacy, b"{broken-json").unwrap();
        assert_eq!(read(&path, MACHINE).unwrap_err(), UNREADABLE);
        assert_eq!(fs::read(&legacy).unwrap(), b"{broken-json");
        assert!(!path.exists());
    }

    // Catches: sharing development instance paths or an unreadable platform machine ID.
    #[test]
    fn development_paths_are_separate_and_machine_id_is_readable() {
        let home = Path::new("invented-home");
        assert_eq!(
            file_path(home, None),
            home.join(".tuicommander-dev").join("credentials.enc")
        );
        assert_eq!(
            file_path(home, Some("agent-test-invented")),
            home.join(".tuicommander-dev")
                .join("instances")
                .join("agent-test-invented")
                .join("credentials.enc")
        );
        // Probe only the platform identifier, never the real credential file or keyring.
        assert_eq!(
            machine_id().unwrap().chars().filter(|c| *c != '-').count(),
            32
        );
    }
}
