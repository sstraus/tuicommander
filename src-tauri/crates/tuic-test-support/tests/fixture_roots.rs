// Where persistent-looking fixtures live. They used to sit in `<checkout>/.tmp`; when a fixture's
// `git init` failed there (the agent sandbox denies the .git/config write), later fixture git
// calls discovered the enclosing REAL repository and ran `git checkout --detach` in it, detaching
// the developer's worktree. The root must stay outside every repository and behind the git fence.

// Catches: the persistent fixture root moving back into (or under) a repository, where a failed
// fixture `git init` lets git discover the surrounding checkout.
#[test]
fn non_temporary_fixture_root_is_outside_every_repository() {
    let root = tuic_test_support::non_temporary_fixture_root();
    let probe = tempfile::tempdir_in(&root).unwrap();
    let mut git = tuic_ipc::process::background_command("git");
    // The process constructor already clears these; the probe must not depend on it.
    for key in tuic_test_support::GIT_LOCATION_OVERRIDES {
        git.env_remove(key);
    }
    let output = git
        .arg("-C")
        .arg(probe.path())
        .args(["rev-parse", "--show-toplevel"])
        // The test process fences git at the scratch root's parent, which would stop
        // discovery before it reached an enclosing checkout and make this pass vacuously.
        .env_remove("GIT_CEILING_DIRECTORIES")
        // Cross-filesystem discovery would change what git finds; a translated message
        // would not match the assertion below.
        .env_remove("GIT_DISCOVERY_ACROSS_FILESYSTEM")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    // Any other failure (git missing, a bad -C path) must not pass for "no repository".
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("not a git repository"),
        "git found a repository above {}: stdout {} stderr {stderr}",
        probe.path().display(),
        String::from_utf8_lossy(&output.stdout)
    );
}

// Catches: the fixture root being spelled through a symlink (`/tmp`, `/var` on macOS) so paths git
// reports physically never compare equal to the fixture's own.
#[test]
fn non_temporary_fixture_root_is_physical() {
    let root = tuic_test_support::non_temporary_fixture_root();
    assert_eq!(root, tuic_ipc::paths::canonical_path(&root).unwrap());
}
