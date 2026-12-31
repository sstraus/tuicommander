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
    story_in(&backend, plan.id, title, file, &[])
}

fn story_in(
    backend: &StoryStore,
    plan_id: String,
    title: &str,
    file: &str,
    dependencies: &[&String],
) -> String {
    let story = backend
        .create_story(NewStory {
            plan_id,
            title: title.into(),
            criteria: vec![format!("{file} says 2")],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: Vec::from_iter((!file.is_empty()).then(|| file.into())),
        })
        .unwrap();
    let mut revision = story.revision;
    for dependency in dependencies {
        revision = backend
            .add_dependency(&story.id, dependency, revision)
            .unwrap()
            .revision;
    }
    story.id
}

/// Two tracked files at "1", committed, so each story edits a tracked file.
#[cfg(unix)]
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

#[cfg(unix)]
fn effect_named<'a>(
    run: &'a NeutralExecution,
    name: &str,
) -> Vec<&'a super::super::neutral_effects::NeutralEffect> {
    run.effects
        .values()
        .filter(|e| e.invocation.descriptor.id.name == name)
        .collect()
}

#[cfg(unix)]
fn observed(name: &'static str) -> impl Fn(&NeutralExecution) -> bool {
    move |run| {
        effect_named(run, name)
            .iter()
            .any(|e| e.observation.is_some())
    }
}

#[cfg(unix)]
fn ended(run: &NeutralExecution) -> bool {
    run.status != NeutralStatus::Running
}

/// The outputs of the one observed effect of this step.
#[cfg(unix)]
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

// These probes execute the packaged scripts against real repositories, without
// replacing Git or hooks. The workflow loop is exercised by the case above.
#[cfg(unix)]
fn hook_repository(name: &str, body: &str, relative: bool) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = dir.path();
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Delivery fixture"],
        vec!["config", "user.email", "fixture@example.invalid"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["config", "core.hooksPath", ""],
    ] {
        git_output(path, &args).unwrap();
    }
    std::fs::write(path.join("alpha.txt"), "1").unwrap();
    let hooks = path.join(if relative { ".hooks" } else { ".git/hooks" });
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join(name);
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\n{}\n",
            body.replace("HOOK_LOG", path.join(".git/hook-calls").to_str().unwrap())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(hooks.join("support"), "support data").unwrap();
    git_output(path, &["add", "."]).unwrap();
    git_output(path, &["commit", "-qm", "base"]).unwrap();
    if relative {
        git_output(path, &["config", "core.hooksPath", ".hooks"]).unwrap();
    } else {
        git_output(path, &["config", "--unset", "core.hooksPath"]).unwrap();
    }
    std::fs::write(path.join("alpha.txt"), "2").unwrap();
    dir
}

#[cfg(unix)]
fn delivery_script(path: &Path, script: &str, inputs: serde_json::Value) -> std::process::Output {
    delivery_script_with(
        path,
        script,
        inputs,
        json!({"verification_policy":"command", "command":["python3","-c",""]}),
        None,
    )
}

#[cfg(unix)]
fn delivery_script_with(
    path: &Path,
    script: &str,
    inputs: serde_json::Value,
    config: serde_json::Value,
    global: Option<&Path>,
) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut command = tuic_ipc::process::background_command("python3");
    command
        .env("HOME", path.join(".git/test-home"))
        .env("XDG_CONFIG_HOME", path.join(".git/test-home/.config"))
        .env_remove("HUSKY");
    if let Some(global) = global {
        command.env("GIT_CONFIG_GLOBAL", global);
    }
    let mut child = command
        .args(["-c", script])
        .current_dir(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"identity":{}, "inputs":inputs, "config":config})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    child.wait_with_output().unwrap()
}

#[cfg(unix)]
fn hook_verification(path: &Path) -> serde_json::Value {
    let result = delivery_script(
        path,
        include_str!("../../../resources/workflow-scripts/plan-delivery/verify.py"),
        json!({"story":{"id":"fixture","title":"fix: alpha"}, "changed":["alpha.txt"]}),
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["data"].clone()
}

#[cfg(unix)]
fn hook_failure(name: &str, body: &str, expected: &str) {
    let repo = hook_repository(name, body, false);
    let base = git_output(repo.path(), &["rev-parse", "HEAD"]).unwrap();
    let result = hook_verification(repo.path());
    assert_eq!(result["passed"], false, "{result}");
    assert_eq!(result["candidate"], json!({}));
    assert!(
        result["report"].as_str().unwrap().contains(expected),
        "{result}"
    );
    assert_eq!(
        git_output(repo.path(), &["rev-parse", "HEAD"]).unwrap(),
        base
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("alpha.txt")).unwrap(),
        "2"
    );
}

#[cfg(unix)]
#[test]
fn failing_commit_hook_reports_its_exit_and_output() {
    hook_failure(
        "pre-commit",
        "echo rejected; exit 7",
        "pre-commit exit 7: rejected",
    );
}

#[cfg(unix)]
#[test]
fn post_commit_failure_is_not_hidden_by_gits_success_status() {
    hook_failure(
        "post-commit",
        "echo post-failed; exit 7",
        "post-commit exit 7: post-failed",
    );
}

#[cfg(unix)]
fn stable_hook_publication(relative: bool, interrupted: bool) {
    let repo = hook_repository(
        "post-commit",
        "test -f \"$(dirname \"$0\")/support\" || exit 8\ngit rev-parse HEAD >> 'HOOK_LOG'",
        relative,
    );
    let path = repo.path();
    let result = hook_verification(path);
    assert_eq!(result["passed"], true, "{result}");
    let candidate = &result["candidate"];
    let commit = candidate["commit"].as_str().unwrap();
    assert_eq!(
        git_output(path, &["rev-parse", "HEAD"]).unwrap(),
        candidate["base"].as_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(path.join(".git/hook-calls")).unwrap(),
        format!("{commit}\n")
    );
    if interrupted {
        git_output(
            path,
            &["update-ref", candidate["ref"].as_str().unwrap(), commit],
        )
        .unwrap();
    }
    let delivered = delivery_script(
        path,
        include_str!("../../../resources/workflow-scripts/plan-delivery/deliver.py"),
        json!({"story":{}, "candidate":candidate, "changed":["alpha.txt"], "reviewed":{ "alpha.txt":" Md4735e3a265e16eee03f59718b9b5d03019c07d8b6c51f90da3a666eec13ab35"}}),
    );
    let output: serde_json::Value = serde_json::from_slice(&delivered.stdout).unwrap();
    assert_eq!(output["data"]["commit"], commit, "{output}");
    assert_eq!(git_output(path, &["rev-parse", "HEAD"]).unwrap(), commit);
    assert_eq!(git_output(path, &["status", "--porcelain"]).unwrap(), "");
    if !interrupted {
        assert_eq!(
            git_output(path, &["reflog", "-1", "--format=%gs"]).unwrap(),
            "commit: fix: alpha (#fixture)"
        );
    }
    assert_eq!(
        std::fs::read_to_string(path.join(".git/hook-calls")).unwrap(),
        format!("{commit}\n"),
        "publication must not run hooks again"
    );
}

#[cfg(unix)]
#[test]
fn tracked_relative_hooks_path_uses_candidate_files() {
    stable_hook_publication(true, false);
}

#[cfg(unix)]
#[test]
fn installed_git_hooks_and_support_files_are_preserved() {
    stable_hook_publication(false, false);
}

#[cfg(unix)]
#[test]
fn crash_after_ref_update_repairs_only_the_index() {
    stable_hook_publication(false, true);
}

/// Writes `there` in the project folder and `here` in the delivery checkout.
#[cfg(unix)]
fn writes_in_the_project_folder(there: &str, here: &str) -> Commands {
    let script = "import subprocess,sys\nsys.stdin.read()\nout=subprocess.run(['git','worktree','list','--porcelain'],capture_output=True,text=True).stdout\nopen(out.splitlines()[0][9:]+'/'+sys.argv[1],'w').write('2')\nif sys.argv[2]: open(sys.argv[2],'w').write('2')\n";
    Commands {
        implement: python(script, &[there, here]),
        ..commands()
    }
}

// Catches (story 3866): an implementer that writes the story into the checkout
// of the user, while the run ends as if nothing happened there. Also for a story
// without a file scope whose delivery has no change and whose report is silent.
#[cfg(unix)]
#[tokio::test]
async fn a_story_file_changed_in_the_project_folder_stops_the_run_and_stays() {
    for (scope, written) in [("alpha.txt", "alpha.txt"), ("", "beta.txt")] {
        let config = scratch_config();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let (f, project, path) = setup_two_files_with(&writes_in_the_project_folder(written, ""));
        let story = scoped_story(&project, "Set the file to 2", scope);
        let id = start_unbound(&f, &project, &story, "project-folder");

        let run = drive_until(&f.owner, &id, observed("implement")).await;

        let observation =
            serde_json::to_value(&effect_named(&run, "implement")[0].observation).unwrap();
        assert_eq!(observation["outcome"]["type"], "uncertain", "{observation}");
        let diagnostic = observation["outcome"]["diagnostic"].as_str().unwrap();
        assert!(
            diagnostic.contains("Changed during this step in the project folder ")
                && diagnostic.ends_with(&format!(": {written}")),
            "{diagnostic}"
        );
        assert_eq!(effect_named(&run, "verify").len(), 0);
        assert_eq!(std::fs::read_to_string(path.join(written)).unwrap(), "2");
    }
}

// Catches: a delivery that stops because the user works on another file.
#[cfg(unix)]
#[tokio::test]
async fn another_file_changed_in_the_project_folder_does_not_stop_the_run() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) =
        setup_two_files_with(&writes_in_the_project_folder("beta.txt", "alpha.txt"));
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let id = start_unbound(&f, &project, &alpha, "other-file");

    let run = drive_until(&f.owner, &id, ended).await;

    assert!(delivered(&run), "{:?}", run.status);
    assert_eq!(std::fs::read_to_string(path.join("beta.txt")).unwrap(), "2");
}

#[cfg(unix)]
#[tokio::test]
async fn crash_before_hook_result_stays_uncertain_and_never_repeats() {
    use std::os::unix::fs::PermissionsExt;
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, path) = setup_two_files();
    let hooks = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let hook = hooks.path().join("pre-commit");
    let calls = hooks.path().join("calls");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho called >> '{}'\nkill -KILL \"$PPID\"\n",
            calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git_output(
        &path,
        &["config", "core.hooksPath", hooks.path().to_str().unwrap()],
    )
    .unwrap();
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let id = start_unbound(&f, &project, &alpha, "hook-crash");
    let run = drive_until(&f.owner, &id, observed("verify")).await;
    let observation = serde_json::to_value(&effect_named(&run, "verify")[0].observation).unwrap();
    assert_eq!(observation["outcome"]["type"], "uncertain", "{observation}");
    let (replayed, _) = f.owner.drive_neutral_turn(&id).unwrap();
    assert_eq!(effect_named(&replayed, "verify").len(), 1);
    assert_eq!(std::fs::read_to_string(calls).unwrap(), "called\n");
}

// Catches: a formatter rewrites the same bytes and only metadata changes.
#[cfg(unix)]
#[test]
fn same_byte_hook_rewrite_keeps_the_tested_candidate() {
    let repo = hook_repository(
        "pre-commit",
        "printf 2 > alpha.txt; git add alpha.txt",
        false,
    );
    let result = hook_verification(repo.path());
    assert_eq!(result["passed"], true, "{result}");
    assert_eq!(
        git_output(
            repo.path(),
            &[
                "show",
                &format!(
                    "{}:alpha.txt",
                    result["candidate"]["commit"].as_str().unwrap()
                )
            ]
        )
        .unwrap(),
        "2"
    );
}

// Catches: installed links and manager-relative support files lose their layout.
#[cfg(unix)]
#[test]
fn installed_hook_layout_preserves_links_and_manager_wrappers() {
    for shape in ["symlink", "dangling", "husky"] {
        let repo = hook_repository("pre-commit", "echo called >> 'HOOK_LOG'", true);
        let path = repo.path();
        if shape == "husky" {
            git_output(path, &["config", "core.hooksPath", ""]).unwrap();
            std::fs::rename(path.join(".hooks"), path.join(".husky")).unwrap();
            std::fs::write(path.join(".gitignore"), ".husky/_\n").unwrap();
            git_output(path, &["add", "-A"]).unwrap();
            git_output(path, &["commit", "-qm", "manager layout"]).unwrap();
            std::fs::write(path.join("alpha.txt"), "3").unwrap();
            std::fs::create_dir(path.join(".husky/_")).unwrap();
            std::fs::write(
                path.join(".husky/_/pre-commit"),
                "#!/usr/bin/env sh\n. \"$(dirname \"$0\")/h\"\n",
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                path.join(".husky/_/pre-commit"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            // Husky 9.1.7's installed h, verbatim from the tagged package source.
            std::fs::write(
                path.join(".husky/_/h"),
                r#"#!/usr/bin/env sh
[ "$HUSKY" = "2" ] && set -x
n=$(basename "$0")
s=$(dirname "$(dirname "$0")")/$n

[ ! -f "$s" ] && exit 0

if [ -f "$HOME/.huskyrc" ]; then
	echo "husky - '~/.huskyrc' is DEPRECATED, please move your code to ~/.config/husky/init.sh"
fi
i="${XDG_CONFIG_HOME:-$HOME/.config}/husky/init.sh"
[ -f "$i" ] && . "$i"

[ "${HUSKY-}" = "0" ] && exit 0

export PATH="node_modules/.bin:$PATH"
sh -e "$s" "$@"
c=$?

[ $c != 0 ] && echo "husky - $n script failed (code $c)"
[ $c = 127 ] && echo "husky - command not found in PATH=$PATH"
exit $c
"#,
            )
            .unwrap();
            git_output(path, &["config", "core.hooksPath", ".husky/_"]).unwrap();
        } else {
            std::os::unix::fs::symlink(
                if shape == "symlink" {
                    "../../.hooks/pre-commit"
                } else {
                    "../../missing"
                },
                path.join(".git/hooks/pre-commit"),
            )
            .unwrap();
            git_output(path, &["config", "--unset", "core.hooksPath"]).unwrap();
        }
        let result = hook_verification(path);
        if shape == "dangling" {
            assert_eq!(result["passed"], false, "{result}");
            assert!(
                result["report"]
                    .as_str()
                    .unwrap()
                    .contains("pre-commit cannot start"),
                "{result}"
            );
        } else {
            assert_eq!(result["passed"], true, "{shape}: {result}");
            assert_eq!(
                std::fs::read_to_string(path.join(".git/hook-calls")).unwrap(),
                "called\n",
                "{shape}"
            );
        }
    }
}

// Catches: an absolute project path executes the source's unreviewed hook.
#[cfg(unix)]
#[test]
fn absolute_project_hook_path_uses_candidate_content_and_directory() {
    let repo = hook_repository(
        "pre-commit",
        "cd \"$(dirname \"$0\")/..\"\ntest \"$(cat alpha.txt)\" = 2 || exit 8\necho candidate >> 'HOOK_LOG'",
        true,
    );
    let path = repo.path();
    // This source edit is outside the candidate's changed-path list.
    std::fs::write(
        path.join(".hooks/pre-commit"),
        "#!/bin/sh\necho source-hook; exit 9\n",
    )
    .unwrap();
    git_output(
        path,
        &[
            "config",
            "core.hooksPath",
            path.join(".hooks").to_str().unwrap(),
        ],
    )
    .unwrap();
    let result = hook_verification(path);
    assert_eq!(result["passed"], true, "{result}");
    assert_eq!(
        std::fs::read_to_string(path.join(".git/hook-calls")).unwrap(),
        "candidate\n"
    );
    assert_eq!(
        std::fs::read_to_string(path.join("alpha.txt")).unwrap(),
        "2"
    );
}

// Catches: a nested Git dispatcher runs global hooks twice and omits local ones.
#[cfg(unix)]
#[test]
fn configured_hooks_run_once_and_report_masked_post_commit_failure() {
    let repo = hook_repository("pre-commit", "echo file >> 'HOOK_LOG'", false);
    let path = repo.path();
    let log = path.join(".git/hook-calls");
    let global = path.join(".git/global-config");
    std::fs::write(
        &global,
        format!(
            "[hook \"global-fixture\"]\n event = pre-commit\n command = echo global >> '{}'\n",
            log.display()
        ),
    )
    .unwrap();
    git_output(path, &["config", "hook.local-fixture.event", "pre-commit"]).unwrap();
    git_output(
        path,
        &[
            "config",
            "hook.local-fixture.command",
            &format!("echo local >> '{}'", log.display()),
        ],
    )
    .unwrap();
    let inputs = json!({"story":{"id":"fixture","title":"fix: alpha"}, "changed":["alpha.txt"]});
    let config = json!({"verification_policy":"command", "command":["python3","-c",""]});
    let verify = include_str!("../../../resources/workflow-scripts/plan-delivery/verify.py");
    let output = delivery_script_with(path, verify, inputs.clone(), config.clone(), Some(&global));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["data"]["passed"], true, "{result}");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "global\nlocal\nfile\n"
    );

    git_output(path, &["config", "hook.post-fixture.event", "post-commit"]).unwrap();
    git_output(
        path,
        &[
            "config",
            "hook.post-fixture.command",
            "echo configured-post-failed; exit 7",
        ],
    )
    .unwrap();
    let output = delivery_script_with(path, verify, inputs, config, Some(&global));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["data"]["passed"], false, "{result}");
    assert!(
        result["data"]["report"]
            .as_str()
            .unwrap()
            .contains("post-commit (post-fixture) exit 7: configured-post-failed"),
        "{result}"
    );
}

// Catches: valid ticket prefixes and trailers are mistaken for unrelated messages.
#[cfg(unix)]
#[test]
fn message_hooks_may_add_prefixes_and_trailers_but_not_remove_the_story() {
    for (body, expected) in [
        (
            "sed -i.bak '1s/^/TICKET: /' \"$1\"; printf '\\nChange-Id: fixture\\n' >> \"$1\"",
            true,
        ),
        ("printf unrelated > \"$1\"", false),
        ("printf '' > \"$1\"", false),
    ] {
        let repo = hook_repository("commit-msg", body, false);
        let result = hook_verification(repo.path());
        assert_eq!(result["passed"], expected, "{result}");
        if expected {
            assert_eq!(
                git_output(
                    repo.path(),
                    &[
                        "show",
                        "-s",
                        "--format=%B",
                        result["candidate"]["commit"].as_str().unwrap()
                    ]
                )
                .unwrap(),
                "TICKET: fix: alpha (#fixture)\n\nChange-Id: fixture"
            );
        }
    }
}

// Catches: symbolic-ref is treated as mandatory when delivering from detached HEAD.
#[cfg(unix)]
#[test]
fn detached_head_delivery_publishes_the_prepared_commit() {
    for with_hook in [false, true] {
        let repo = hook_repository("pre-commit", "echo called >> 'HOOK_LOG'", false);
        let path = repo.path();
        if !with_hook {
            std::fs::remove_file(path.join(".git/hooks/pre-commit")).unwrap();
        }
        git_output(path, &["checkout", "--detach", "-q"]).unwrap();
        let result = hook_verification(path);
        assert_eq!(result["passed"], true, "{result}");
        assert_eq!(result["candidate"]["ref"], "HEAD");
        let output = delivery_script(
            path,
            include_str!("../../../resources/workflow-scripts/plan-delivery/deliver.py"),
            json!({"story":{}, "candidate":result["candidate"], "changed":["alpha.txt"], "reviewed":{"alpha.txt":" Md4735e3a265e16eee03f59718b9b5d03019c07d8b6c51f90da3a666eec13ab35"}}),
        );
        let delivered: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(delivered["outcome"], "ok", "{delivered}");
        assert_eq!(
            git_output(path, &["rev-parse", "HEAD"]).unwrap(),
            result["candidate"]["commit"].as_str().unwrap()
        );
        assert_eq!(git_output(path, &["status", "--porcelain"]).unwrap(), "");
        if with_hook {
            assert_eq!(
                std::fs::read_to_string(path.join(".git/hook-calls")).unwrap(),
                "called\n"
            );
        }
    }
}

// Catches: a stopped timeout becomes uncertain, or loses the started hook's output.
#[cfg(unix)]
#[test]
fn preparation_timeouts_return_corrections_with_available_output() {
    let source = include_str!("../../../resources/workflow-scripts/plan-delivery/verify.py");
    let replace = |script: &str, from: &str, to: &str| {
        assert_eq!(script.matches(from).count(), 1, "{from}");
        script.replace(from, to)
    };
    // The short limit starts when the command has written its output. Git, Python and
    // the hook can start as late as the machine wants; a command that ends early goes on.
    let wait = "        code=p.wait(timeout=max(0.001,seconds))\n";
    let after = |ready: &str| {
        let script =
            format!("        while p.poll() is None and not ({ready}): time.sleep(0.01)\n{wait}");
        replace(source, wait, &script)
    };
    for hook_timeout in [false, true] {
        let repo = hook_repository("pre-commit", "echo started-hook-output; sleep 60", false);
        let path = repo.path();
        let (script, command) = if hook_timeout {
            (
                replace(
                    &after(
                        "any('started-hook-output' in open(os.path.join(tmp,n)).read() for n in os.listdir(tmp) if n.startswith('hook-') and n.endswith('.json'))",
                    ),
                    "min(120,",
                    "min(0.5,",
                ),
                json!(["python3", "-c", ""]),
            )
        } else {
            std::fs::remove_file(path.join(".git/hooks/pre-commit")).unwrap();
            (
                replace(
                    &after("b'stdin-closed' in output"),
                    "1800-120-5-(time.monotonic()-started)",
                    "0.5",
                ),
                json!([
                    "python3",
                    "-c",
                    "import sys,time; assert sys.stdin.read()==''; print('stdin-closed',flush=True); time.sleep(60)"
                ]),
            )
        };
        let output = delivery_script_with(
            path,
            &script,
            json!({"story":{"id":"fixture","title":"fix: alpha"}, "changed":["alpha.txt"]}),
            json!({"verification_policy":"command", "command":command}),
            None,
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["outcome"], "ok", "{result}");
        assert_eq!(result["data"]["passed"], false, "{result}");
        let report = result["data"]["report"].as_str().unwrap();
        assert!(report.contains("deadline"), "{report}");
        if hook_timeout {
            assert!(
                report.contains("pre-commit: started-hook-output"),
                "{report}"
            );
        } else {
            assert!(report.contains("stdin-closed"), "{report}");
        }
    }
}

// Catches: no changes consume the three correction attempts on a failed commit.
#[cfg(unix)]
#[tokio::test]
async fn unchanged_delivery_reports_nothing_to_deliver_without_retrying() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.implement = python("import sys; sys.stdin.read()", &[]);
    let (f, project, path) = setup_two_files_with(&commands);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let before = commit_count(&path);
    let id = start_unbound(&f, &project, &alpha, "unchanged");
    let run = drive_until(&f.owner, &id, ended).await;
    assert_eq!(effect_named(&run, "implement").len(), 1);
    assert_eq!(outputs(&run, "deliver")["diagnostic"], "nothing to deliver");
    assert_eq!(commit_count(&path), before);
}

// Catches: a delivery that commits on the user's branch, stops on or publishes
// the user's staged file, loses the result of a dependency, or drops its checkout before the cleanup.
#[tokio::test]
async fn delivery_on_main_with_a_staged_user_file_commits_only_on_its_own_branch() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut commands = commands();
    commands.implement = python(
        "import sys\np=sys.stdin.read()\nopen('beta.txt' if 'Set beta' in p else 'alpha.txt','w').write('2')\n",
        &[],
    );
    let (f, project, path) = setup_two_files_with(&commands);
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    *f.owner.state.lock() = Arc::downgrade(&f.state);
    git_output(&path, &["branch", "-m", "main"]).unwrap();
    std::fs::write(path.join("user.txt"), "mine").unwrap();
    git_output(&path, &["add", "user.txt"]).unwrap();
    let main = git_output(&path, &["rev-parse", "main"]).unwrap();
    let index = git_output(&path, &["write-tree"]).unwrap();

    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let backend = StoryStore::open().unwrap();
    let plan = backend.get_story(&alpha).unwrap().plan_id;
    let beta = story_in(&backend, plan, "Set beta to 2", "beta.txt", &[&alpha]);

    let mut parent = main.clone();
    for (story, branch, file) in [
        (&alpha, "delivery/set-alpha-to-2-*", "alpha.txt"),
        (&beta, "delivery/set-beta-to-2-*", "beta.txt"),
    ] {
        let run = settled(&f.owner, &start(&f.state, &project, story, "main")).await;
        assert!(delivered(&run), "{:?}", run.status);
        let checkouts = || {
            git_output(&path, &["worktree", "list", "--porcelain"])
                .unwrap()
                .matches("worktree ")
                .count()
        };
        assert_eq!(checkouts(), 2, "the run keeps its checkout");
        let released = super::super::native_fanout::release(&f.state, &f.owner.store, &run)
            .await
            .unwrap();
        assert_eq!(released[0]["disposition"], "released", "{released}");
        assert_eq!(checkouts(), 1);
        let branch = git_output(
            &path,
            &["branch", "--list", "--format=%(refname:short)", branch],
        )
        .unwrap();
        assert_eq!(branch.lines().count(), 1, "one delivery branch: {branch}");
        assert_eq!(head_files(&path, &branch), file);
        assert_eq!(
            git_output(&path, &["rev-parse", &format!("{branch}^")]).unwrap(),
            parent
        );
        let commit = git_output(&path, &["rev-parse", &branch]).unwrap();
        let runs = neutral_action(
            &f.state,
            &project,
            NeutralAction::DeliveryRuns {
                include_policy: false,
                story: story.clone(),
            },
            Some(NativeCaller::Owner),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(runs).unwrap()["value"][0]["result"],
            json!({
                "branch": branch, "base": parent, "commit": commit,
                "tree": git_output(&path, &["rev-parse", &format!("{commit}^{{tree}}")]).unwrap(),
            })
        );
        parent = commit;

        assert_eq!(
            git_output(&path, &["symbolic-ref", "HEAD"]).unwrap(),
            "refs/heads/main"
        );
        assert_eq!(git_output(&path, &["rev-parse", "main"]).unwrap(), main);
        assert_eq!(git_output(&path, &["write-tree"]).unwrap(), index);
        assert_eq!(
            git_output(&path, &["status", "--porcelain", "-uall"]).unwrap(),
            "A  user.txt"
        );
        assert_eq!(
            std::fs::read_to_string(path.join("user.txt")).unwrap(),
            "mine"
        );
    }
}

// Catches: results on separate branches block the dependent story, its review
// shows the changes of its dependencies, a nested dependency adds a merge, or a
// conflict leaves a branch, a checkout or a moved project branch behind. Also: a solved
// conflict that still blocks the story, and an incomplete solution that counts as one.
#[tokio::test]
async fn dependent_delivery_starts_from_a_merge_of_separate_dependency_results() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let commands = Commands {
        implement: python(
            "import re,sys\nf,v=re.search(r'Set (\\S+) to (\\d)',sys.stdin.read()).groups()\nopen(f,'w').write(v)\n",
            &[],
        ),
        verify: python("", &[]),
        // Approves only a diff that holds the story's own file and nothing else.
        review: python(
            "import re,sys\np=sys.stdin.read()\nown=re.search(r'Set (\\S+) to',p).group(1)\nprint('APPROVE' if re.findall(r'diff --git a/(\\S+)',p)==[own] else 'FIX')\n",
            &[],
        ),
    };
    let (f, project, path) = setup_two_files_with(&commands);
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    *f.owner.state.lock() = Arc::downgrade(&f.state);
    std::fs::write(path.join("user.txt"), "mine").unwrap();
    git_output(&path, &["add", "user.txt"]).unwrap();
    let git = |args: &[&str]| git_output(&path, args).unwrap();
    let user_checkout = || {
        [
            git(&["symbolic-ref", "HEAD"]),
            git(&["rev-parse", "HEAD"]),
            git(&["write-tree"]),
            git(&["status", "--porcelain", "-uall"]),
        ]
    };
    let untouched = user_checkout();
    let backend = StoryStore::open().unwrap();
    let plan = backend
        .create_plan(NewPlan {
            project: project.clone(),
            title: "Merge plan".into(),
            source: "plans/delivery.md".into(),
        })
        .unwrap();
    let deliver = async |file: &str, value: &str, dependencies: &[&String]| {
        let title = format!("Set {file} to {value}");
        let story = story_in(&backend, plan.id.clone(), &title, file, dependencies);
        let run = settled(&f.owner, &start(&f.state, &project, &story, "merge")).await;
        (story, run)
    };
    let result = |run: &NeutralExecution| {
        super::super::delivery_checkout::result(run)
            .unwrap_or_else(|| panic!("not delivered: {:?}", run.status))
    };

    let (alpha, run) = deliver("alpha.txt", "2", &[]).await;
    let alpha_result = result(&run);
    let (beta, run) = deliver("beta.txt", "2", &[]).await;
    let beta_result = result(&run);
    assert_eq!(user_checkout(), untouched);

    // Two clean results: the base is their merge, the commit is the story alone.
    let (gamma, run) = deliver("gamma.txt", "2", &[&alpha, &beta]).await;
    let gamma_result = result(&run);
    let mut parents: Vec<_> = git(&["rev-parse", &format!("{}^@", gamma_result.base)])
        .lines()
        .map(str::to_owned)
        .collect();
    parents.sort();
    let mut expected = vec![alpha_result.commit.clone(), beta_result.commit.clone()];
    expected.sort();
    assert_eq!(parents, expected);
    for file in ["alpha.txt", "beta.txt", "gamma.txt"] {
        let content = git(&["show", &format!("{}:{file}", gamma_result.commit)]);
        assert_eq!(content, "2", "{file}");
    }
    assert_eq!(head_files(&path, &gamma_result.commit), "gamma.txt");
    assert_eq!(user_checkout(), untouched);

    // One result already contains the other: it is the base, without a merge.
    let (_, run) = deliver("delta.txt", "2", &[&alpha, &gamma]).await;
    assert_eq!(result(&run).base, gamma_result.commit);
    assert_eq!(user_checkout(), untouched);

    let (other, run) = deliver("alpha.txt", "3", &[]).await;
    let other_result = result(&run);
    let left = || [git(&["branch", "--list"]), git(&["worktree", "list"])];
    let before = left();
    let (epsilon, run) = deliver("epsilon.txt", "2", &[&alpha, &other]).await;
    assert_eq!(
        run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    let steps = serde_json::to_string(&run.effects.values().collect::<Vec<_>>()).unwrap();
    let conflict =
        |a: &str, b: &str| format!("the dependency results on {a} and {b} conflict in alpha.txt; ");
    let (a, b) = (&alpha_result.branch, &other_result.branch);
    assert!(
        steps.contains(&conflict(a, b)) || steps.contains(&conflict(b, a)),
        "{steps}"
    );
    assert_eq!(left(), before);
    let owned = super::super::native_fanout::inventory(&f.owner.store, &run.run.id).unwrap();
    assert_eq!(owned, json!([]));
    assert_eq!(user_checkout(), untouched);

    // The reason names the branch for the solution. It counts when it contains both results.
    let joined = steps
        .split_once("checkout of the local branch ")
        .and_then(|(_, rest)| rest.split_once(' '))
        .unwrap_or_else(|| panic!("no branch in {steps}"))
        .0;
    let solution = scratch_config();
    let solution = solution.path().join("joined");
    let folder = solution.to_str().unwrap();
    git(&["worktree", "add", "-b", joined, folder, a]);
    let run = settled(&f.owner, &start(&f.state, &project, &epsilon, "half")).await;
    assert_eq!(
        run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    git_output(&solution, &["merge", "--no-edit", "-s", "ours", b]).unwrap();
    let solved = git(&["rev-parse", joined]);
    let run = settled(&f.owner, &start(&f.state, &project, &epsilon, "solved")).await;
    let epsilon_result = result(&run);
    assert_eq!(epsilon_result.base, solved);
    assert_eq!(head_files(&path, &epsilon_result.commit), "epsilon.txt");
    assert_eq!(git(&["rev-parse", joined]), solved);
    assert_eq!(user_checkout(), untouched);
}

// Catches: a run that ends without a result leaves its checkout behind, or its
// cleanup deletes the branch or the uncommitted work of a stopped implementer;
// a cancel before the script starts blocks the next delivery of the project.
// One project for each case: a script cancelled while it runs keeps the project
// lease until the operator resolves its mutation.
#[cfg(unix)]
#[tokio::test]
async fn ended_delivery_without_a_result_removes_only_a_clean_checkout() {
    use std::os::unix::fs::PermissionsExt;
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    for (title, cancel_after, disposition) in [
        ("Cancel during the creation", Some("creating"), "released"),
        ("Block with no change", None, "released"),
        ("Cancel a clean checkout", Some("clean"), "released"),
        ("Cancel a dirty checkout", Some("dirty"), "retained"),
    ] {
        let marks = scratch_config();
        let mark = |name: &str| marks.path().join(name);
        let mut commands = commands();
        commands.implement = python(
            "import os,sys,time\np=sys.stdin.read()\nif 'Block' in p: sys.exit(0)\nif 'dirty' in p: open('alpha.txt','w').write('2')\nopen(os.path.join(sys.argv[1],'dirty' if 'dirty' in p else 'clean'),'w').close()\ntime.sleep(100)\n",
            &[marks.path().to_str().unwrap()],
        );
        let (f, project, path) = setup_two_files_with(&commands);
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        *f.owner.state.lock() = Arc::downgrade(&f.state);
        let base = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
        let checkouts = || {
            git_output(&path, &["worktree", "list", "--porcelain"])
                .unwrap()
                .matches("worktree ")
                .count()
        };
        if cancel_after == Some("creating") {
            // Git runs this hook inside `worktree add`: the creation waits for the test.
            let hook = mark("post-checkout");
            let script = format!(
                "#!/bin/sh\n: > '{}'\nn=0\nwhile [ ! -e '{}' ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done\n",
                mark("creating").display(),
                mark("continue").display()
            );
            std::fs::write(&hook, script).unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            let hooks = marks.path().to_str().unwrap();
            git_output(&path, &["config", "core.hooksPath", hooks]).unwrap();
        }
        let story = scoped_story(&project, title, "alpha.txt");
        let id = start(&f.state, &project, &story, "end");
        let owned =
            || super::super::native_fanout::inventory(&f.owner.store, &id).unwrap()[0].clone();
        if let Some(name) = cancel_after {
            wait_for(title, || mark(name).exists()).await;
            // A progress event may move the sequence between the read and the cancel.
            wait_for(title, || {
                let run = f.owner.store.neutral_execution(&id).unwrap();
                let cancel = NeutralAction::Cancel {
                    run_id: id.clone(),
                    command_id: "cancel".into(),
                    expected_sequence: run.sequence,
                };
                neutral_action(&f.state, &project, cancel, Some(NativeCaller::Owner)).is_ok()
            })
            .await;
        }
        let run = settled(&f.owner, &id).await;
        let expected = match cancel_after {
            None => NeutralStatus::Completed {
                outcome: "blocked".into(),
            },
            Some(_) => NeutralStatus::Cancelled,
        };
        assert_eq!(run.status, expected, "{title}");
        if cancel_after == Some("creating") {
            assert!(owned()["allocation"].is_null(), "no receipt yet");
            // Let the release at the end of the run find no checkout to remove.
            tokio::time::sleep(Duration::from_millis(500)).await;
            std::fs::write(mark("continue"), "").unwrap();
        }
        if disposition == "retained" {
            // Without a running script, only the changed file may hold the checkout.
            wait_for(title, || {
                let run = f.owner.store.neutral_execution(&id).unwrap();
                super::super::delivery_checkout::scripts_stopped(&f.owner.store, &run).is_ok()
            })
            .await;
            super::super::delivery_checkout::release(&f.state, &f.owner.store, &id).await;
            let kept = owned();
            assert_eq!(kept["disposition"], "retained", "{kept}");
            assert_eq!(checkouts(), 2);
            let checkout = Path::new(kept["allocation"]["workspace"]["id"].as_str().unwrap());
            assert_eq!(
                std::fs::read_to_string(checkout.join("alpha.txt")).unwrap(),
                "2"
            );
            git_output(checkout, &["checkout", "--", "alpha.txt"]).unwrap();
            f.state.workflow_runtime.wake(&id);
        }
        wait_for(title, || owned()["disposition"] == "released").await;
        assert_eq!(checkouts(), 1, "{title}");
        let branch = owned()["branch"].as_str().unwrap().to_owned();
        assert_eq!(
            git_output(&path, &["rev-parse", &branch]).unwrap(),
            base,
            "{title}: the branch stays"
        );
        if cancel_after == Some("creating") {
            let next = scoped_story(&project, "Block after the cancel", "alpha.txt");
            let next = start(&f.state, &project, &next, "end");
            let run = settled(&f.owner, &next).await;
            assert_eq!(
                run.status,
                NeutralStatus::Completed {
                    outcome: "blocked".into()
                }
            );
        }
    }
}

/// Outer hang bound for a state that another task reaches.
#[cfg(unix)]
async fn wait_for(what: &str, reached: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !reached() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}: state not reached"));
}

#[cfg(unix)]
#[path = "delivery_settlement_tests.rs"]
mod delivery_settlement_tests;

#[cfg(unix)]
#[path = "delivery_merge_tests.rs"]
mod delivery_merge_tests;

#[cfg(unix)]
#[path = "bot_permission_tests.rs"]
mod bot_permission_tests;
