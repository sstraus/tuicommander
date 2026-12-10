// Where persistent-looking fixtures live. They used to sit in `<checkout>/.tmp`; when a fixture's
// `git init` failed there (the agent sandbox denies the .git/config write), later fixture git
// calls discovered the enclosing REAL repository and ran `git checkout --detach` in it, detaching
// the developer's worktree. The root must stay outside every repository and behind the git fence.

use std::process::Command;

// Catches: the persistent fixture root moving back into (or under) a repository, where a failed
// fixture `git init` lets git discover the surrounding checkout.
#[test]
fn non_temporary_fixture_root_is_outside_every_repository() {
    let root = tuic_test_support::non_temporary_fixture_root();
    let probe = tempfile::tempdir_in(&root).unwrap();
    let output = Command::new("git")
        .arg("-C")
        .arg(probe.path())
        .args(["rev-parse", "--show-toplevel"])
        // The test process fences git at the scratch root's parent, which would stop
        // discovery before it reached an enclosing checkout and make this pass vacuously.
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_DISCOVERY_ACROSS_FILESYSTEM")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    // Assert git *found no repository*, not merely that it failed: a dubious-ownership
    // refusal or a bad environment also exits non-zero and would pass vacuously.
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("not a git repository"),
        "expected \"not a git repository\" above {}; status {:?}, stdout {:?}, stderr {:?}",
        probe.path().display(),
        output.status,
        String::from_utf8_lossy(&output.stdout),
        stderr
    );
}

// Catches: the fixture root being spelled through a symlink (`/tmp`, `/var` on macOS) so paths git
// reports physically never compare equal to the fixture's own.
#[test]
fn non_temporary_fixture_root_is_physical() {
    let root = tuic_test_support::non_temporary_fixture_root();
    if cfg!(windows) {
        // The physical path, minus the verbatim `\\?\` prefix Git for Windows rejects.
        assert!(
            !root.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            root.display()
        );
        assert!(root.exists());
    } else {
        assert_eq!(root, root.canonicalize().unwrap());
    }
}
