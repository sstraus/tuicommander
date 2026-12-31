//! The project's verification checks: `.tuic/checks.toml` in a repository the
//! user has opened in TUICommander (Boss decision 2026-12-06).
//!
//! ```toml
//! [[check]]
//! id = "unit"
//! argv = ["cargo", "nextest", "run"]
//! timeout_secs = 300
//! ```
//!
//! This file is the only source of host check definitions. A run, a publication
//! and a caller name checks by id only; the command line always comes from here,
//! and only for a project the user registered, so a repository the user never
//! opened cannot make TUICommander execute its commands.
use crate::workflows::CheckDefinition;
use serde::Deserialize;
use std::path::Path;
use tuic_ipc::paths::CanonicalPath as _;

const CHECKS_FILE: &str = ".tuic/checks.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChecksFile {
    #[serde(default)]
    check: Vec<FileCheck>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileCheck {
    id: String,
    argv: Vec<String>,
    timeout_secs: u32,
}

/// The checks `project` declares, or none when it is not a registered
/// repository or has no checks file. A file that does not parse or validate is
/// an error, never a silently empty list.
pub(super) fn load(project: &Path, registered: &[String]) -> Result<Vec<CheckDefinition>, String> {
    if !registered.iter().any(|path| {
        Path::new(path)
            .canonicalize_verbatim()
            .is_ok_and(|path| path == project)
    }) {
        return Ok(Vec::new());
    }
    let file = project.join(CHECKS_FILE);
    // A symlink must not lead outside the project: the file is trusted because
    // the user opened this repository, not because of where a link points.
    let file = match file.canonicalize_verbatim() {
        Ok(file) if file.starts_with(project) => file,
        Ok(_) => return Err(format!("{CHECKS_FILE} must stay inside the project")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("read {CHECKS_FILE}: {error}")),
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("read {CHECKS_FILE}: {e}"))?;
    let parsed: ChecksFile = toml::from_str(&text).map_err(|e| format!("{CHECKS_FILE}: {e}"))?;
    let checks: Vec<CheckDefinition> = parsed
        .check
        .into_iter()
        .map(|check| CheckDefinition {
            id: check.id,
            argv: check.argv,
            timeout_secs: check.timeout_secs,
        })
        .collect();
    crate::workflows::store::validate_checks(&checks)?;
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with(file: Option<&str>) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let project = dir.path().canonicalize_verbatim().unwrap();
        if let Some(text) = file {
            std::fs::create_dir(project.join(".tuic")).unwrap();
            std::fs::write(project.join(CHECKS_FILE), text).unwrap();
        }
        (dir, project)
    }

    fn registered(project: &Path) -> Vec<String> {
        vec![project.to_string_lossy().into_owned()]
    }

    const UNIT: &str =
        "[[check]]\nid = \"unit\"\nargv = [\"cargo\", \"test\"]\ntimeout_secs = 300\n";

    // Catches: the file being read but its command line or limits lost on the way
    // to the trusted definition the runner executes.
    #[test]
    fn a_registered_project_gets_the_checks_its_file_declares() {
        let (_dir, project) = project_with(Some(UNIT));
        assert_eq!(
            load(&project, &registered(&project)).unwrap(),
            [CheckDefinition {
                id: "unit".into(),
                argv: vec!["cargo".into(), "test".into()],
                timeout_secs: 300,
            }]
        );
    }

    // Catches: a repository the user never opened making TUICommander run its
    // commands, because its file was read without the registration check.
    #[test]
    fn an_unregistered_project_gets_no_checks_even_with_a_file() {
        let (_dir, project) = project_with(Some(UNIT));
        assert_eq!(load(&project, &[]).unwrap(), Vec::new());
    }

    #[test]
    fn a_registered_project_without_a_file_has_no_checks() {
        let (_dir, project) = project_with(None);
        assert_eq!(load(&project, &registered(&project)).unwrap(), Vec::new());
    }

    // Catches: a damaged or unsafe file read as "no checks", which would hide the
    // refusal behind an unknown-check error, or a shell launcher let through.
    #[test]
    fn a_damaged_or_shell_check_file_is_an_error() {
        for text in [
            "not toml [",
            "[[check]]\nid = \"unit\"\nargv = [\"cargo\"]\n",
            "[[check]]\nid = \"unit\"\nargv = [\"sh\", \"-c\", \"true\"]\ntimeout_secs = 5\n",
            "[[check]]\nid = \"unit\"\nargv = [\"cargo\"]\ntimeout_secs = 5\nextra = 1\n",
        ] {
            let (_dir, project) = project_with(Some(text));
            assert!(load(&project, &registered(&project)).is_err(), "{text}");
        }
    }

    // Catches: a link in `.tuic` pointing outside the project supplying commands.
    #[cfg(unix)]
    #[test]
    fn a_checks_file_linked_from_outside_the_project_is_refused() {
        let (_outside, other) = project_with(Some(UNIT));
        let (_dir, project) = project_with(None);
        std::fs::create_dir(project.join(".tuic")).unwrap();
        std::os::unix::fs::symlink(other.join(CHECKS_FILE), project.join(CHECKS_FILE)).unwrap();
        assert!(load(&project, &registered(&project)).is_err());
    }

    // Catches: "verification step always refused with unknown host verification
    // check in production" - the host answering from an empty table instead of
    // the opened project's file - and an unconfigured name accepted or refused
    // without naming the check.
    #[test]
    #[serial_test::serial]
    fn the_production_host_reads_the_opened_projects_file_and_refuses_other_names() {
        use crate::workflows::neutral_host::NeutralCatalogHost;
        let (_dir, project) = project_with(Some(UNIT));
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().to_path_buf());
        std::fs::write(
            config.path().join("repositories.json"),
            serde_json::json!({"repos": {project.to_string_lossy(): {}}}).to_string(),
        )
        .unwrap();
        let state = std::sync::Arc::new(crate::state::tests_support::make_test_app_state());
        let host = super::super::NativeHost::install(&state).unwrap();

        let found = host
            .verification_checks(&project, &["unit".into()])
            .unwrap();
        assert_eq!(found[0].argv, ["cargo", "test"]);
        let refused = host
            .verification_checks(&project, &["lint".into()])
            .unwrap_err();
        assert!(refused.contains("lint"), "{refused}");
    }
}
