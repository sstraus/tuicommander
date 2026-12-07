use super::*;
use std::io::{Cursor, Write};

const KEY: &str = "linux64";

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap()
}

fn zip_of(entries: &[(&str, u32, &str)]) -> Cursor<Vec<u8>> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, mode, content) in entries {
        let options = zip::write::SimpleFileOptions::default().unix_permissions(*mode & 0o777);
        if *mode & 0o170000 == 0o120000 {
            writer.add_symlink(*name, *content, options).unwrap();
        } else {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
    }
    let mut out = writer.finish().unwrap();
    out.set_position(0);
    out
}

fn install_build(root: &Path, version: &str) {
    let exe = root.join(version).join(executable_rel(KEY));
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(exe, "bin").unwrap();
}

#[test]
fn platform_keys_follow_the_official_names_and_linux_arm64_is_unsupported() {
    assert_eq!(platform_key_of("macos", "aarch64"), Ok("mac-arm64"));
    assert_eq!(platform_key_of("macos", "x86_64"), Ok("mac-x64"));
    assert_eq!(platform_key_of("linux", "x86_64"), Ok("linux64"));
    assert_eq!(platform_key_of("windows", "x86_64"), Ok("win64"));
    assert_eq!(platform_key_of("windows", "x86"), Ok("win32"));
    let err = platform_key_of("linux", "aarch64").unwrap_err();
    assert!(err.contains("no build"), "{err}");
}

// Catches: taking the wrong channel or platform entry, or a non-HTTPS URL.
#[test]
fn pick_selects_the_stable_entry_for_the_platform() {
    let json = r#"{"channels":{
      "Beta":{"version":"9.0.0.0","downloads":{"chrome":[{"platform":"linux64","url":"https://x/beta.zip"}]}},
      "Stable":{"version":"1.2.3.4","downloads":{"chrome":[
        {"platform":"mac-x64","url":"https://x/mac.zip"},
        {"platform":"linux64","url":"https://x/linux.zip"}]}}}}"#;
    assert_eq!(
        pick(json, "linux64").unwrap(),
        Pick {
            version: "1.2.3.4".into(),
            url: "https://x/linux.zip".into()
        }
    );
    assert!(pick(json, "win64").unwrap_err().contains("win64"));
    let http = json.replace("https://x/linux.zip", "http://x/linux.zip");
    assert!(pick(&http, "linux64").unwrap_err().contains("HTTPS"));
}

// Catches: a partial download or a scratch directory being picked as the current build.
#[test]
fn current_ignores_scratch_dirs_and_incomplete_versions_and_takes_the_newest() {
    let dir = scratch();
    let root = dir.path();
    assert_eq!(current_in(root, KEY), None);
    install_build(root, "99.0.0.0"); // complete but lexically/numerically checked below
    fs::create_dir_all(
        root.join(".partial-200.0.0.0-1")
            .join(executable_rel(KEY).parent().unwrap()),
    )
    .unwrap();
    fs::write(
        root.join(".partial-200.0.0.0-1").join(executable_rel(KEY)),
        "x",
    )
    .unwrap();
    fs::create_dir_all(root.join("300.0.0.0")).unwrap(); // no executable inside
    install_build(root, "100.0.0.0");
    assert_eq!(
        current_in(root, KEY),
        Some(root.join("100.0.0.0").join(executable_rel(KEY)))
    );
}

// Catches: promote leaving older versions or scratch dirs behind, or accepting an empty archive.
#[test]
fn promote_renames_atomically_and_prunes_older_versions() {
    let dir = scratch();
    let root = dir.path();
    install_build(root, "1.0.0.0");
    let partial = new_partial(root, "2.0.0.0").unwrap();
    let exe = partial.join("extracted").join(executable_rel(KEY));
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "new").unwrap();
    promote(root, &partial, "2.0.0.0", KEY).unwrap();
    assert!(root.join("2.0.0.0").join(executable_rel(KEY)).is_file());
    assert!(!root.join("1.0.0.0").exists());
    assert!(!partial.exists());

    let empty = new_partial(root, "3.0.0.0").unwrap();
    fs::create_dir(empty.join("extracted")).unwrap();
    assert!(promote(root, &empty, "3.0.0.0", KEY).is_err());
    assert!(!root.join("3.0.0.0").exists());
    assert!(
        root.join("2.0.0.0").exists(),
        "a failed promote must not prune"
    );
}

// Catches: extraction dropping the exec bit or flattening a symlink (the macOS bundle needs both).
#[cfg(unix)]
#[test]
fn extract_keeps_exec_bits_and_symlinks() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch();
    let archive = zip_of(&[
        ("chrome/chrome", 0o755, "bin"),
        ("chrome/data.txt", 0o644, "data"),
        ("chrome/Current", 0o120777, "chrome"),
    ]);
    extract_zip(archive, dir.path()).unwrap();
    let mode = |name: &str| {
        fs::metadata(dir.path().join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("chrome/chrome"), 0o755);
    assert_eq!(mode("chrome/data.txt"), 0o644);
    let link = dir.path().join("chrome/Current");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("chrome"));
}

// Catches: an archive writing outside the extraction directory (path or symlink escape).
#[cfg(unix)]
#[test]
fn extract_rejects_escaping_paths_and_symlinks() {
    let dir = scratch();
    let slip = zip_of(&[("../evil", 0o644, "x")]);
    assert!(
        extract_zip(slip, dir.path())
            .unwrap_err()
            .contains("Unsafe path")
    );
    let absolute = zip_of(&[("a/link", 0o120777, "/etc/passwd")]);
    assert!(
        extract_zip(absolute, dir.path())
            .unwrap_err()
            .contains("Unsafe symlink")
    );
    let up = zip_of(&[("a/link", 0o120777, "../../out")]);
    assert!(
        extract_zip(up, dir.path())
            .unwrap_err()
            .contains("Unsafe symlink")
    );
    assert!(!dir.path().parent().unwrap().join("evil").exists());
}
