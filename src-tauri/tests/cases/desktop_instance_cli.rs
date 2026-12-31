//! Desktop boot must decide folder ownership before touching persistent state.
#![cfg(all(feature = "desktop", unix))]

use std::{
    fs::{self, File},
    path::Path,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

struct TestChild(Child);

impl Drop for TestChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
    fn collect(root: &Path, dir: &Path, files: &mut Vec<(std::path::PathBuf, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                files.push((relative, None));
                collect(root, &path, files);
            } else {
                files.push((relative, Some(fs::read(path).unwrap())));
            }
        }
    }
    let mut files = Vec::new();
    collect(dir, dir, &mut files);
    files.sort();
    files
}

#[test]
fn desktop_second_process_preserves_owned_folder() {
    // Cover an existing public identity, corrupt config recovery and first-run
    // generation. Hook assets and credentials must also stay unchanged.
    for seed in ["identity", "corrupt", "empty"] {
        let temp = tempfile::Builder::new()
            .prefix("desktop-instance-owner-")
            .tempdir_in(tuic_test_support::test_temp_root())
            .unwrap();
        let home = temp.path().join("home");
        let platform = if cfg!(target_os = "macos") {
            home.join("Library/Application Support")
        } else {
            home.join(".config")
        };
        let dir = platform
            .join("com.tuic.commander")
            .join("instances")
            .join("boot-owner-test");
        fs::create_dir_all(dir.join("agent-hooks")).unwrap();
        if seed == "identity" {
            fs::write(
                dir.join("config.json"),
                b"{\n  \"font_family\": \"monospace\", \"font_size\": 14, \"theme\": \"dark\",\n  \"services\": {\"push\": {\"vapid_public_key\": \"existing-public-key\", \"vapid_private_key_exists\": true}, \"auth\": {\"session_token_exists\": true}}\n}\n",
            ).unwrap();
        } else if seed == "corrupt" {
            fs::write(dir.join("config.json"), b"invalid-json").unwrap();
        }
        fs::write(dir.join("agent-hooks/sentinel"), b"existing hook asset").unwrap();
        let lock = File::create(dir.join("instance.lock")).unwrap();
        lock.lock().unwrap();
        let before = snapshot(&home);
        let config_before = fs::read(dir.join("config.json")).ok();
        let stderr = File::create(temp.path().join("stderr")).unwrap();
        let started = Instant::now();
        let mut child = TestChild(
            tuic_ipc::process::background_command(env!("CARGO_BIN_EXE_tuicommander"))
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("APPDATA", &platform)
                .env("XDG_CONFIG_HOME", &platform)
                .env("TUIC_APP_INSTANCE", "boot-owner-test")
                .env("TMPDIR", temp.path())
                .env_remove("TUIC_CREDENTIAL_FILE")
                .env_remove("TUIC_VAULT_PASSWORD")
                .env_remove("TUIC_DEV_BUILD_EXE")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(stderr)
                .spawn()
                .unwrap(),
        );
        // The five-second lock handover wait starts after process initialization.
        // Keep startup inside a separate outer hang bound, without delaying exit.
        let deadline = started + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break Some(status);
            }
            // Stop the pre-fix process as soon as the forbidden write occurs;
            // it must not continue through desktop/server initialization.
            if fs::read(dir.join("config.json")).ok() != config_before || Instant::now() >= deadline
            {
                child.0.kill().unwrap();
                child.0.wait().unwrap();
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let stderr = fs::read_to_string(temp.path().join("stderr")).unwrap();
        assert_eq!(
            fs::read(dir.join("config.json")).ok(),
            config_before,
            "config bytes changed: {stderr}"
        );
        assert_eq!(
            snapshot(&home),
            before,
            "non-owner wrote persistent state: {stderr}"
        );
        let status = status.unwrap_or_else(|| {
            panic!(
                "non-owner must exit before the hang bound ({:?}): {stderr}",
                started.elapsed()
            )
        });
        assert!(!status.success(), "non-owner must refuse boot: {stderr}");
        assert!(
            stderr.contains("already owned by a running TUICommander"),
            "{stderr}"
        );
    }
}
