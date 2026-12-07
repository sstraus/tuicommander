//! One project workspace shared by several story deliveries: a run holds the
//! workspace from its first edit to its end, and deliver commits only the
//! run's own reviewed change. Child of `plan_delivery_tests` to share its
//! fixture; only the agent commands are local test programs.
use super::*;

/// The beta implementer also reverts alpha.txt, as an agent that "cleans up"
/// changes it does not recognise. Every implementer may leave a tool file.
const IMPLEMENT: &str = "import os,subprocess,sys\np=sys.stdin.read()\nos.makedirs('.tool',exist_ok=True)\nopen('.tool/state','w').write('x')\nif 'Set beta' in p:\n    subprocess.run(['git','checkout','--','alpha.txt'])\n    open('beta.txt','w').write('2')\nelse:\n    open('alpha.txt','w').write('2')\n";

fn commands() -> Commands {
    Commands {
        implement: python(IMPLEMENT, &[]),
        verify: python("", &[]),
        review: python("import sys\nsys.stdin.read()\nprint('APPROVE')", &[]),
    }
}

fn scoped_story(project: &str, title: &str, file: &str) -> String {
    let backend = StoryStore::open().unwrap();
    let plan = backend
        .create_plan(NewPlan {
            project: project.into(),
            title: format!("{title} plan"),
            source: "plans/delivery.md".into(),
        })
        .unwrap();
    backend
        .create_story(NewStory {
            plan_id: plan.id,
            title: title.into(),
            criteria: vec![format!("{file} says 2")],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![file.into()],
        })
        .unwrap()
        .id
}

/// Two tracked files at "1", committed, so each story edits a tracked file.
fn setup_two_files() -> (Fixture, String, std::path::PathBuf) {
    setup_two_files_with(&commands())
}

fn setup_two_files_with(commands: &Commands) -> (Fixture, String, std::path::PathBuf) {
    let (f, project) = setup();
    let path = f.context.workspace_path().to_owned();
    for file in ["alpha.txt", "beta.txt"] {
        std::fs::write(path.join(file), "1").unwrap();
    }
    git_output(&path, &["add", "alpha.txt", "beta.txt"]).unwrap();
    git_output(&path, &["commit", "-q", "-m", "files"]).unwrap();
    install_with(&f, &project, commands);
    (f, project, path)
}

fn effect_named<'a>(
    run: &'a NeutralExecution,
    name: &str,
) -> Vec<&'a super::super::neutral_effects::NeutralEffect> {
    run.effects
        .values()
        .filter(|e| e.invocation.descriptor.id.name == name)
        .collect()
}

fn observed(name: &'static str) -> impl Fn(&NeutralExecution) -> bool {
    move |run| {
        effect_named(run, name)
            .iter()
            .any(|e| e.observation.is_some())
    }
}

fn ended(run: &NeutralExecution) -> bool {
    run.status != NeutralStatus::Running
}

fn blocked(run: &NeutralExecution) -> bool {
    run.status
        == NeutralStatus::Completed {
            outcome: "blocked".into(),
        }
}

/// The outputs of the one observed effect of this step.
fn outputs(run: &NeutralExecution, name: &str) -> serde_json::Value {
    let effects = effect_named(run, name);
    assert_eq!(effects.len(), 1, "one {name} effect");
    serde_json::to_value(&effects[0].observation).unwrap()["outcome"]["result"]["outputs"].clone()
}

fn head_files(path: &Path, rev: &str) -> String {
    git_output(path, &["show", "--name-only", "--format=", rev])
        .unwrap()
        .trim()
        .to_owned()
}

// Catches: a second delivery editing the shared working tree between the first
// run's implement and deliver steps (the lease was per step), so its agent
// reverts the first story's uncommitted file and the first deliver commits
// nothing of its own, or a deliver stages a path another run changed.
#[tokio::test]
async fn second_delivery_waits_for_the_workspace_until_the_first_run_ends() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) = setup_two_files();
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let beta = scoped_story(&project, "Set beta to 2", "beta.txt");
    let before = commit_count(&path);
    let a = start_unbound(&f, &project, &alpha, "a");
    let b = start_unbound(&f, &project, &beta, "b");

    drive_until(&f.owner, &a, observed("implement")).await;
    let waiting = drive_until(&f.owner, &b, |run| {
        observed("implement")(run)
            || effect_named(run, "implement")
                .iter()
                .any(|e| e.resource_wait.is_some())
    })
    .await;
    let implement = effect_named(&waiting, "implement");
    assert!(
        implement.iter().all(|e| !e.dispatched),
        "the beta implementer ran while the alpha run held the workspace"
    );
    assert_eq!(
        implement[0]
            .resource_wait
            .as_ref()
            .map(|w| w.owner_run.as_str()),
        Some(a.as_str())
    );

    let first = drive_until(&f.owner, &a, ended).await;
    assert!(delivered(&first), "{:?}", first.status);
    let second = drive_until(&f.owner, &b, ended).await;
    assert!(delivered(&second), "{:?}", second.status);
    assert_eq!(commit_count(&path), before + 2);
    assert_eq!(head_files(&path, "HEAD~1"), "alpha.txt");
    assert_eq!(head_files(&path, "HEAD"), "beta.txt");
    assert_eq!(git_output(&path, &["show", "HEAD:alpha.txt"]).unwrap(), "2");
    assert_eq!(git_output(&path, &["show", "HEAD:beta.txt"]).unwrap(), "2");
}

// Catches: the change set counting tool files the agent run created outside
// the story's file scope (.mdkb/, probe directories), which the reviewer then
// rejects and deliver commits.
#[tokio::test]
async fn untracked_tool_files_outside_the_file_scope_stay_out_of_the_change_set() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) = setup_two_files();
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let run_id = start_unbound(&f, &project, &alpha, "tool");
    let run = drive_until(&f.owner, &run_id, ended).await;
    assert!(delivered(&run), "{:?}", run.status);
    assert_eq!(outputs(&run, "implement")["changed"], json!(["alpha.txt"]));
    assert_eq!(head_files(&path, "HEAD"), "alpha.txt");
    assert!(path.join(".tool/state").exists());
}

// Catches: verification passing with a new out-of-scope file the commit omits.
#[tokio::test]
async fn delivery_blocks_when_verification_needs_a_new_out_of_scope_file() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.implement = python(
        "from pathlib import Path\nPath('alpha.txt').write_text('2')\nPath('required.txt').write_text('verification input')",
        &[],
    );
    commands.verify = python(
        "from pathlib import Path\nassert Path('alpha.txt').read_text() == '2'\nassert Path('required.txt').is_file(), 'candidate excludes required.txt'\nassert Path('required.txt').read_text() == 'verification input'",
        &[],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let run_id = start_unbound(&f, &project, &alpha, "verification-scope");
    let first_attempt = drive_until(&f.owner, &run_id, observed("verify")).await;
    let verification = outputs(&first_attempt, "verify");
    assert_eq!(verification["passed"], false, "{verification}");
    assert!(
        verification["report"].as_str().is_some_and(
            |report| report.contains("AssertionError: candidate excludes required.txt")
        ),
        "{verification}"
    );
    let run = drive_until(&f.owner, &run_id, ended).await;
    assert_eq!(git_output(&path, &["rev-parse", "HEAD"]).unwrap(), before);
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(
        std::fs::read_to_string(path.join("required.txt")).unwrap(),
        "verification input",
    );
}

// Catches: a verifier approving its own changes instead of the delivery tree.
#[tokio::test]
async fn delivery_refuses_when_verifier_changes_a_tracked_candidate_file() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.verify = python(
        "from pathlib import Path\np=Path('alpha.txt')\nassert p.read_text() == '2'\np.write_text('9')\nassert p.read_text() == '9'\nprint('checked the rewritten input')",
        &[],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let run_id = start_unbound(&f, &project, &alpha, "verifier-rewrites-tracked-file");
    let verified = drive_until(&f.owner, &run_id, observed("verify")).await;
    let verification = outputs(&verified, "verify");
    let run = drive_until(&f.owner, &run_id, ended).await;

    assert_eq!(
        git_output(&path, &["rev-parse", "HEAD"]).unwrap(),
        before,
        "verification of rewritten bytes must not advance HEAD"
    );
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(verification["passed"], false, "{verification}");
    assert_eq!(verification["candidate"], serde_json::json!({}));
    assert!(
        verification["report"].as_str().is_some_and(|report| {
            report.contains("Verification modified tracked candidate files: alpha.txt")
        }),
        "{verification}"
    );
    assert_eq!(
        std::fs::read_to_string(path.join("alpha.txt")).unwrap(),
        "2"
    );
}

// Catches: rejecting allowed output outside the candidate or delivering a tree other than the one verified.
#[tokio::test]
async fn delivery_keeps_verifier_output_outside_the_verified_commit() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let external = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let artifact = external.path().join("verification-output.txt");
    let mut commands = commands();
    commands.verify = python(
        "from pathlib import Path\nimport sys\ncandidate = Path.cwd().resolve()\noutput = Path(sys.argv[1]).resolve()\nassert candidate not in output.parents\nassert Path('alpha.txt').read_text() == '2'\nassert Path('beta.txt').read_text() == '1'\noutput.write_bytes(b'checked alpha=2, beta=1')",
        &[artifact.to_str().unwrap()],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = commit_count(&path);
    let run_id = start_unbound(&f, &project, &alpha, "external-verifier-output");
    let verified = drive_until(&f.owner, &run_id, observed("verify")).await;
    let verification = outputs(&verified, "verify");
    assert_eq!(verification["passed"], true, "{verification}");
    let verified_tree = verification["candidate"]["tree"].as_str().unwrap();
    assert_ne!(verified_tree, "");
    let run = drive_until(&f.owner, &run_id, ended).await;
    let head = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    assert_eq!(outputs(&run, "deliver")["commit"], json!(head));
    assert_eq!(commit_count(&path), before + 1);
    assert_eq!(
        git_output(&path, &["rev-parse", "HEAD^{tree}"]).unwrap(),
        verified_tree
    );
    assert_eq!(
        git_output(
            &path,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]
        )
        .unwrap(),
        "alpha.txt"
    );
    assert!(
        !git_output(&path, &["ls-tree", "-r", "--name-only", "HEAD"])
            .unwrap()
            .lines()
            .any(|name| name == "verification-output.txt")
    );
    assert_eq!(
        std::fs::read(&artifact).unwrap(),
        b"checked alpha=2, beta=1"
    );
}

// Catches: exit-time comparison missing a tracked rewrite restored before exit.
#[tokio::test]
async fn delivery_refuses_when_verifier_changes_and_restores_a_tracked_candidate_file() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.verify = python(
        "from pathlib import Path\np=Path('alpha.txt')\nassert p.read_text() == '2'\np.write_text('9')\nassert p.read_text() == '9'\np.write_text('2')\nassert p.read_text() == '2'\nprint('checked the rewritten input')",
        &[],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let run_id = start_unbound(&f, &project, &alpha, "verifier-restores-tracked-file");
    let verified = drive_until(&f.owner, &run_id, observed("verify")).await;
    let verification = outputs(&verified, "verify");
    let run = drive_until(&f.owner, &run_id, ended).await;

    assert_eq!(
        git_output(&path, &["rev-parse", "HEAD"]).unwrap(),
        before,
        "verification of temporarily rewritten bytes must not advance HEAD"
    );
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(verification["passed"], false, "{verification}");
    assert_eq!(verification["candidate"], serde_json::json!({}));
    assert!(
        verification["report"].as_str().is_some_and(|report| {
            report.contains("Verification modified tracked candidate files: alpha.txt")
        }),
        "{verification}"
    );
    assert_eq!(
        std::fs::read_to_string(path.join("alpha.txt")).unwrap(),
        "2"
    );
}

// Catches: a pre-commit hook re-staging different bytes after candidate verification.
#[cfg(unix)]
#[tokio::test]
async fn delivery_does_not_publish_a_tree_rewritten_by_a_git_hook() {
    use std::os::unix::fs::PermissionsExt;

    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.verify = python(
        "from pathlib import Path\nassert Path('alpha.txt').read_text() == '2'",
        &[],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let hooks = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let hook = hooks.path().join("pre-commit");
    std::fs::write(
        &hook,
        "#!/bin/sh\nset -eu\nprintf 9 > alpha.txt\ngit add -- alpha.txt\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git_output(
        &path,
        &["config", "core.hooksPath", hooks.path().to_str().unwrap()],
    )
    .unwrap();

    let run_id = start_unbound(&f, &project, &alpha, "hook-rewrites-tree");
    let verified = drive_until(&f.owner, &run_id, observed("verify")).await;
    assert_eq!(outputs(&verified, "verify")["passed"], true);
    let run = drive_until(&f.owner, &run_id, ended).await;
    let head = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    assert_eq!(head, before, "a refusal must not advance HEAD");
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(
        outputs(&run, "deliver")["diagnostic"],
        "automatic delivery cannot run repository commit hooks: pre-commit"
    );
    assert_eq!(
        std::fs::read_to_string(path.join("alpha.txt")).unwrap(),
        "2"
    );
    assert_eq!(git_output(&path, &["show", ":alpha.txt"]).unwrap(), "1");
}

// Catches: deliver committing a state nobody reviewed: a reviewed path that
// another writer reverted after the review must block, not deliver.
#[tokio::test]
async fn deliver_refuses_when_a_reviewed_path_changed_after_the_review() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) = setup_two_files();
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = commit_count(&path);
    let run_id = start_unbound(&f, &project, &alpha, "moved");
    drive_until(&f.owner, &run_id, observed("review")).await;
    std::fs::write(path.join("alpha.txt"), "1").unwrap();
    let run = drive_until(&f.owner, &run_id, ended).await;
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(commit_count(&path), before);
    let deliver = outputs(&run, "deliver");
    assert_eq!(deliver["commit"], json!(""));
    assert!(
        deliver["diagnostic"]
            .as_str()
            .unwrap()
            .contains("alpha.txt"),
        "{deliver}"
    );
}

// Catches: deliver committing the whole index, so a path another process
// staged rides along in the story's delivery commit.
#[tokio::test]
async fn deliver_refuses_a_path_another_process_staged() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) = setup_two_files();
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = commit_count(&path);
    let run_id = start_unbound(&f, &project, &alpha, "staged");
    drive_until(&f.owner, &run_id, observed("review")).await;
    std::fs::write(path.join("beta.txt"), "9").unwrap();
    git_output(&path, &["add", "beta.txt"]).unwrap();
    let run = drive_until(&f.owner, &run_id, ended).await;
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(commit_count(&path), before);
    let deliver = outputs(&run, "deliver");
    assert!(
        deliver["diagnostic"].as_str().unwrap().contains("beta.txt"),
        "{deliver}"
    );
    assert_eq!(
        git_output(&path, &["diff", "--cached", "--name-only"])
            .unwrap()
            .trim(),
        "beta.txt",
        "a refusal leaves the index as it found it"
    );
}
