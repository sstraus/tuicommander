//! The merge of a delivery into a private local branch, through the public
//! setting and start, with real Git repositories. Child of
//! `delivery_workspace_tests` for its fixture.
use super::*;
use crate::workflows::run::neutral_effects::{EffectObservation, EffectOutcome};
use crate::workflows::run::neutral_execution::NeutralResult;
use crate::workflows::run::{delivery_checkout, plan_delivery};

/// Sets the file that the story names; `mark` holds the programs' shared files.
pub(super) const IMPLEMENT: &str = "import re,sys\nf,v=re.search(r'Set (\\S+) to (\\d)',sys.stdin.read()).groups()\nopen(f,'w').write(v)\n";
/// Records the two files that it checked, and rejects the pair 2/9.
const VERIFY: &str = "import sys\npair=open('alpha.txt').read()+open('beta.txt').read()\nopen(sys.argv[1]+'/checked','a').write(pair+'\\n')\nsys.exit(pair=='29')\n";
/// Approves. The first time it also runs the interruption of the case.
const REVIEW: &str = "import os,subprocess,sys\nsys.stdin.read()\nmark=sys.argv[1]+'/reviewed'\nif not os.path.exists(mark):\n    open(mark,'w').close()\n    subprocess.run(['sh','-ec',sys.argv[2]],cwd=sys.argv[3],check=True)\nprint('APPROVE')\n";

struct Case {
    f: Fixture,
    project: String,
    path: std::path::PathBuf,
    marks: tempfile::TempDir,
    bot: String,
}

impl Case {
    /// A project on `main`, with a delivery that `interrupt` disturbs after the
    /// checks of the first commit. `MARKS` in it is the folder `marks`.
    fn new(interrupt: &str) -> Self {
        let marks = scratch_config();
        let mark = marks.path().to_str().unwrap();
        let interrupt = &interrupt.replace("MARKS", mark);
        let (mut f, project) = setup();
        let path = f.context.workspace_path().to_owned();
        for file in ["alpha.txt", "beta.txt"] {
            std::fs::write(path.join(file), "1").unwrap();
        }
        git_output(&path, &["add", "alpha.txt", "beta.txt"]).unwrap();
        git_output(&path, &["commit", "-q", "-m", "files"]).unwrap();
        git_output(&path, &["branch", "-M", "main"]).unwrap();
        install_with(
            &f,
            &project,
            &Commands {
                implement: python(IMPLEMENT, &[]),
                verify: python(VERIFY, &[mark]),
                review: python(REVIEW, &[mark, interrupt, path.to_str().unwrap()]),
            },
        );
        // The public actions read the default run database.
        f.owner = RuntimeOwner::acquire(&crate::db::path(crate::db::WORKFLOW_RUNS_DB)).unwrap();
        f.owner.neutral_host(f.host.clone());
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        *f.owner.state.lock() = Arc::downgrade(&f.state);
        crate::config::replace_repositories_for_test(json!({"repos":{&project:{}}})).unwrap();
        let bot = crate::bots::create_at(
            &crate::db::path(crate::db::TUIC_DB),
            serde_json::from_value(json!({
                "name":"Orchestrator", "botType":"orchestrator", "harness":"ego",
                "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
                "repositoryScope":"all_registered_read_write", "workingFolder":mark,
                "notesFolder":mark, "boundary":"Deliver locally", "triggersPaused":true,
                "contractVersion":"1"
            }))
            .unwrap(),
            1,
        )
        .unwrap()
        .id;
        Self {
            f,
            project,
            path,
            marks,
            bot,
        }
    }

    fn git(&self, args: &[&str]) -> String {
        git_output(&self.path, args).unwrap()
    }

    fn act(&self, action: serde_json::Value, caller: NativeCaller) -> serde_json::Value {
        let action = serde_json::from_value(action).unwrap();
        let reply = neutral_action(&self.f.state, &self.project, action, Some(caller)).unwrap();
        serde_json::to_value(reply).unwrap()["value"].clone()
    }

    fn limit(&self, fields: serde_json::Value) -> serde_json::Value {
        let mut action = json!({"action":"delivery_limit"});
        action
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.act(action, NativeCaller::Owner)
    }

    /// Set the target branch, then allow the revision that this publishes.
    fn merge_into(&self, target: &str) {
        let revision = self.limit(json!({}))["publication"]["revision"].clone();
        let set =
            self.limit(json!({"allow":true, "expected_revision":revision, "target_branch":target}));
        assert_eq!(set["allowed"], false, "a new target needs a new permission");
        let revision = set["publication"]["revision"].clone();
        let allowed = self.limit(json!({"allow":true, "expected_revision":revision}));
        assert_eq!(allowed["allowed"], true);
        assert_eq!(allowed["target_branch"], target);
    }

    fn start(&self, file: &str) -> (String, String) {
        let story = scoped_story(&self.project, &format!("Set {file} to 2"), file);
        let run = self.act(
            json!({"action":"start_delivery", "story":story, "key":"merge"}),
            NativeCaller::Agent(self.bot.clone()),
        );
        let run = run["snapshot"]["run"]["id"].as_str().unwrap().to_owned();
        (story, run)
    }

    async fn deliver(&self, file: &str) -> (String, NeutralExecution) {
        let (story, run) = self.start(file);
        (story, settled(&self.f.owner, &run).await)
    }

    fn checked(&self) -> String {
        std::fs::read_to_string(self.marks.path().join("checked")).unwrap()
    }
}

fn blocked(run: &NeutralExecution) -> bool {
    run.status
        == NeutralStatus::Completed {
            outcome: "blocked".into(),
        }
}

fn diagnostics(run: &NeutralExecution) -> Vec<String> {
    effect_named(run, "merge")
        .iter()
        .map(|effect| {
            serde_json::to_value(&effect.observation).unwrap()["outcome"]["result"]["outputs"]["diagnostic"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

// Catches: a merge of another commit than the reviewed one, a push, a target that
// only moves when it is checked out, a stop on or a loss of an unrelated local
// change, a lost record in the story, and a graph that keeps the merge after the
// setting is removed.
#[tokio::test]
async fn delivery_merges_the_reviewed_commit_into_the_local_target_without_a_push() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let case = Case::new("true");
    let root = || {
        WorkflowStore::open()
            .unwrap()
            .list_neutral_drafts(&case.project)
            .unwrap()
            .remove(0)
            .definition
    };
    let without_target = root();
    // Git resolves all of them, `Main` on a case-insensitive disk, to a commit of main.
    for name in ["Main", "main~0", "main@{0}"] {
        let action = serde_json::from_value(json!({
            "action":"delivery_limit", "allow":true, "expected_revision":1, "target_branch":name,
        }))
        .unwrap();
        let refused = neutral_action(
            &case.f.state,
            &case.project,
            action,
            Some(NativeCaller::Owner),
        )
        .map(|_| name)
        .unwrap_err();
        assert!(
            refused.contains("existing local branch"),
            "{name}: {refused}"
        );
    }
    let remote = scratch_config();
    git_output(remote.path(), &["init", "-q", "--bare"]).unwrap();
    case.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    case.git(&["push", "-q", "origin", "main"]);
    let pushed = git_output(remote.path(), &["for-each-ref"]).unwrap();
    case.merge_into("main");

    let before = case.git(&["rev-parse", "main"]);
    std::fs::write(case.path.join("beta.txt"), "8").unwrap();
    let (story, run) = case.deliver("alpha.txt").await;
    assert!(delivered(&run), "{:?} {:?}", run.status, diagnostics(&run));
    let commit = outputs(&run, "deliver")["commit"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(case.git(&["rev-parse", "main"]), commit);
    assert_eq!(case.git(&["rev-parse", "main^"]), before);
    assert_eq!(case.git(&["status", "--porcelain"]), "M beta.txt");
    let on_disk = |file: &str| std::fs::read_to_string(case.path.join(file)).unwrap();
    assert_eq!([on_disk("alpha.txt"), on_disk("beta.txt")], ["2", "8"]);
    std::fs::write(case.path.join("beta.txt"), "1").unwrap();
    let runs = case.act(
        json!({"action":"delivery_runs", "story":story}),
        NativeCaller::Owner,
    );
    assert_eq!(runs[0]["result"]["commit"], commit);
    assert_eq!(runs[0]["result"]["target"], "main");
    // Catches closing from workflow success alone or checks of a different head.
    let evidence = &runs[0]["evidence"];
    assert_eq!(evidence["commit"], commit);
    assert_eq!(evidence["verification"]["policy"], "command");
    assert_eq!(evidence["verification"]["command"][1], "-c");
    assert_eq!(evidence["verification"]["command"][2], VERIFY);
    assert_eq!(evidence["verification"]["passed"], true);
    assert_eq!(evidence["verification"]["report"], "");
    assert_eq!(evidence["review"]["approved"], true);
    assert_eq!(evidence["review"]["findings"], "APPROVE");
    assert_eq!(evidence["review"]["criteria"], json!(["alpha.txt says 2"]));
    assert_eq!(evidence["review"]["criteria_supplied"], true);
    assert_eq!(evidence["review"]["criteria_current"], true);
    assert_eq!(
        evidence["review"]["criteria_current_error"],
        serde_json::Value::Null
    );
    let changed = json!({"criteria":["alpha.txt says 3"]});
    let stale = delivery_checkout::evidence(&run, Ok(&changed))
        .unwrap()
        .unwrap();
    assert_eq!(stale["review"]["criteria_current"], false);
    let unavailable = "story backend unavailable".to_owned();
    let unknown = delivery_checkout::evidence(&run, Err(&unavailable))
        .unwrap()
        .unwrap();
    assert_eq!(
        unknown["review"]["criteria_current"],
        serde_json::Value::Null
    );
    assert_eq!(unknown["review"]["criteria_current_error"], unavailable);
    let mut foreign = run.clone();
    for effect in foreign
        .effects
        .values_mut()
        .filter(|effect| plan_delivery::is_step(&effect.invocation.descriptor.id, "verify"))
    {
        if let Some(EffectObservation {
            outcome:
                EffectOutcome::Completed {
                    result: NeutralResult::Completed { outputs, .. },
                },
            ..
        }) = &mut effect.observation
        {
            outputs.get_mut("candidate").unwrap()["commit"] = json!("d".repeat(40));
        }
    }
    assert_eq!(
        delivery_checkout::evidence(&foreign, Ok(&changed)).unwrap(),
        None
    );
    for missing in ["verify", "review"] {
        let mut incomplete = run.clone();
        incomplete
            .effects
            .retain(|_, effect| !plan_delivery::is_step(&effect.invocation.descriptor.id, missing));
        assert_eq!(
            delivery_checkout::evidence(&incomplete, Ok(&changed)).unwrap(),
            None,
            "{missing}"
        );
    }
    let notes: Vec<_> = StoryStore::open()
        .unwrap()
        .list_notes(&story)
        .unwrap()
        .into_iter()
        .map(|note| note.text)
        .collect();
    assert_eq!(
        notes,
        [format!(
            "Merged commit {commit} into the local branch main."
        )]
    );

    // The user works on another branch: only the target moves.
    case.git(&["switch", "-q", "-c", "side", &before]);
    let (_, run) = case.deliver("beta.txt").await;
    assert!(delivered(&run), "{:?} {:?}", run.status, diagnostics(&run));
    assert_eq!(case.git(&["rev-parse", "main^"]), commit);
    assert_eq!(case.git(&["show", "main:beta.txt"]), "2");
    assert_eq!(case.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(case.git(&["status", "--porcelain"]), "");
    assert_eq!(
        git_output(remote.path(), &["for-each-ref"]).unwrap(),
        pushed
    );

    let revision = case.limit(json!({}))["publication"]["revision"].clone();
    let cleared =
        case.limit(json!({"allow":true, "expected_revision":revision, "target_branch":""}));
    assert_eq!(cleared.get("target_branch"), None);
    assert_eq!(root(), without_target);
}

// Catches: the commit that was checked on the old target lands on the new one, or
// the combination lands without a check and a review of its own.
#[tokio::test]
async fn moved_target_gets_the_combined_commit_only_after_it_passes_the_checks() {
    let config = scratch_config();
    for (beta, lands) in [("5", true), ("9", false)] {
        let config = config.path().join(beta);
        std::fs::create_dir(&config).unwrap();
        let _guard = crate::config::set_config_dir_override(config);
        let case = Case::new(&format!(
            "printf {beta} > beta.txt; git commit -q -m moved beta.txt"
        ));
        case.merge_into("main");
        let (_, run) = case.deliver("alpha.txt").await;
        let main = case.git(&["log", "--format=%s", "main"]);
        assert_eq!(case.checked(), format!("21\n2{beta}\n"));
        assert_eq!(case.git(&["show", "main:beta.txt"]), beta);
        assert_eq!(case.git(&["status", "--porcelain"]), "");
        if lands {
            assert!(delivered(&run), "{:?} {:?}", run.status, diagnostics(&run));
            assert_eq!(effect_named(&run, "review").len(), 2);
            assert_eq!(case.git(&["show", "main:alpha.txt"]), "2");
            assert_eq!(head_files(&case.path, "main"), "alpha.txt");
            assert_eq!(case.git(&["show", "-s", "--format=%s", "main^"]), "moved");
            let result = super::super::super::delivery_checkout::result(&run).unwrap();
            assert_eq!(result.commit, case.git(&["rev-parse", "main"]));
            assert_eq!(
                super::super::super::delivery_checkout::stop_reason(&run),
                None
            );
        } else {
            assert!(blocked(&run), "{:?}", run.status);
            assert_eq!(main.lines().next(), Some("moved"));
            assert_eq!(case.git(&["show", "main:alpha.txt"]), "1");
        }
    }
}

// Catches: a conflict, a user's uncommitted file, a withdrawn permission or a new
// revision that still changes the target, or a stop without its reason.
#[tokio::test]
async fn stopped_merge_names_its_reason_and_leaves_the_target_unchanged() {
    let config = scratch_config();
    let wait =
        "n=0; while [ ! -e MARKS/continue ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done";
    for (name, interrupt, moved, reason) in [
        (
            "conflict",
            "printf 7 > alpha.txt; git commit -q -m moved alpha.txt",
            true,
            "the delivery conflicts with main in alpha.txt",
        ),
        (
            "dirty",
            "printf 7 > alpha.txt",
            false,
            "would be overwritten by merge:\n\talpha.txt",
        ),
        (
            "withdrawn",
            wait,
            false,
            "permission for this project was withdrawn",
        ),
        ("republished", wait, false, "changed after this run started"),
    ] {
        let config = config.path().join(name);
        std::fs::create_dir(&config).unwrap();
        let _guard = crate::config::set_config_dir_override(config);
        let case = Case::new(interrupt);
        case.merge_into("main");
        let before = case.git(&["rev-parse", "main"]);
        let (story, id) = case.start("alpha.txt");
        if interrupt == wait {
            wait_for(name, || case.marks.path().join("reviewed").exists()).await;
            if name == "withdrawn" {
                case.limit(json!({"allow":false}));
            } else {
                // The bot keeps the permission for the revision of this run.
                let revision = case.limit(json!({}))["publication"]["revision"].clone();
                case.limit(json!({"allow":true, "expected_revision":revision, "target_branch":""}));
            }
            std::fs::write(case.marks.path().join("continue"), "").unwrap();
        }
        let run = settled(&case.f.owner, &id).await;
        assert!(blocked(&run), "{name}: {:?}", run.status);
        let stopped = diagnostics(&run);
        assert_eq!(stopped.len(), 1, "{name}");
        assert!(stopped[0].contains(reason), "{name}: {}", stopped[0]);
        let runs = case.act(
            json!({"action":"delivery_runs", "story":story}),
            NativeCaller::Owner,
        );
        let line = stopped[0].split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(runs[0]["reason"], line, "{name}");
        let expected = if moved { "main^" } else { "main" };
        assert_eq!(case.git(&["rev-parse", expected]), before, "{name}");
        let content = if moved { "7" } else { "1" };
        assert_eq!(case.git(&["show", "main:alpha.txt"]), content, "{name}");
        let dirty = if name == "dirty" { "M alpha.txt" } else { "" };
        assert_eq!(case.git(&["status", "--porcelain"]), dirty, "{name}");
        let on_disk = std::fs::read_to_string(case.path.join("alpha.txt")).unwrap();
        assert_eq!(on_disk, if interrupt == wait { "1" } else { "7" });
        assert_eq!(StoryStore::open().unwrap().list_notes(&story).unwrap(), []);
    }
}

// Catches: a last attempt that checks a combination which no merge can follow, or
// a stop that does not say that the target kept moving.
#[tokio::test]
async fn target_that_moves_during_every_check_stops_with_its_own_reason() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let case =
        Case::new("printf 5 >> beta.txt; git commit -q -m moved beta.txt; rm MARKS/reviewed");
    case.merge_into("main");
    let (_, run) = case.deliver("alpha.txt").await;
    assert!(blocked(&run), "{:?}", run.status);
    assert_eq!(case.checked(), "21\n215\n2155\n");
    let reasons = diagnostics(&run);
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    let stopped = |reason: &&String| reason.contains("main kept moving");
    assert_eq!(reasons.iter().filter(stopped).count(), 1, "{reasons:?}");
    assert_eq!(case.git(&["show", "main:alpha.txt"]), "1");
    assert_eq!(case.git(&["show", "main:beta.txt"]), "1555");
}

// Catches: a merge that Git finished and whose result was lost, which stays
// unfinished, is not in the story, or is there twice.
#[tokio::test]
async fn merge_that_lost_its_result_is_completed_and_recorded_once() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let case = Case::new("true");
    // Git runs it after the target moved; the parent of Git is the script.
    let marks = case.marks.path().to_str().unwrap().to_owned();
    hook(
        &case.path,
        "post-merge",
        &format!("touch {marks}/killed; kill -9 $(ps -o ppid= -p $PPID)"),
    );
    case.merge_into("main");
    let (story, run) = case.deliver("alpha.txt").await;
    assert!(case.marks.path().join("killed").exists());
    assert!(delivered(&run), "{:?} {:?}", run.status, diagnostics(&run));
    let result = super::super::super::delivery_checkout::result(&run).unwrap();
    assert_eq!(result.commit, case.git(&["rev-parse", "main"]));
    assert_eq!(result.target.as_deref(), Some("main"));
    let notes = || StoryStore::open().unwrap().list_notes(&story).unwrap();
    let noted = notes();
    assert_eq!(noted.len(), 1);
    assert!(noted[0].text.contains(&result.commit));
    // After a restart nobody waits for the script, and the note can already exist.
    let mut lost = effect_named(&run, "merge")[0].clone();
    let concluded = lost.observation.take();
    let recovered = case.f.host.reconcile(lost).await.unwrap();
    assert_eq!(Some(recovered), concluded);
    assert_eq!(notes(), noted);
}

// Catches: a target that the first start drops, an agent that can choose one, and a
// start that replaces the target of an installed workflow.
#[tokio::test]
async fn first_start_of_the_owner_saves_the_target_branch() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    git_output(Path::new(&project), &["branch", "-M", "main"]).unwrap();
    // The story does not exist, so the start stops after the installation.
    let start = |caller| {
        let action = serde_json::from_value(json!({
            "action":"start_delivery", "story":"none", "key":"first",
            "verify_command":["true"], "target_branch":"main",
        }))
        .unwrap();
        neutral_action(&f.state, &project, action, Some(caller))
            .map(|_| ())
            .unwrap_err()
    };
    let limit = || {
        let action = serde_json::from_value(json!({"action":"delivery_limit"})).unwrap();
        let reply = neutral_action(&f.state, &project, action, Some(NativeCaller::Owner)).unwrap();
        serde_json::to_value(reply).unwrap()["value"].clone()
    };
    use crate::workflows::neutral_api::refusal;
    assert_eq!(
        start(NativeCaller::Agent("trusted".into())),
        refusal::DELIVERY_LIMIT_OWNER
    );
    assert_eq!(limit()["publication"], json!(null));
    start(NativeCaller::Owner);
    let saved = limit();
    assert_eq!(saved["target_branch"], "main");
    // The installation publishes the shipped graph, then the one with the target.
    assert_eq!(saved["publication"]["revision"], 2);
    assert_eq!(saved["allowed"], false);
    assert_eq!(
        start(NativeCaller::Owner),
        refusal::PUBLICATION_REVISION_STALE
    );
    assert_eq!(limit(), saved);
}

pub(super) fn hook(repository: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hooks = repository.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let file = hooks.join(name);
    std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    git_output(
        repository,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    )
    .unwrap();
}

/// The shipped step alone, with a user's checkout of `main` and a delivery that
/// sets a.txt to 2 and adds notes.txt.
struct Step {
    root: tempfile::TempDir,
    base: String,
    commit: String,
}

impl Step {
    fn new() -> Self {
        let root = scratch_config();
        let user = root.path().join("user");
        std::fs::create_dir(&user).unwrap();
        let git = |path: &Path, args: &[&str]| git_output(path, args).unwrap();
        git(&user, &["init", "-q", "-b", "main"]);
        git(&user, &["config", "user.name", "Workflow Test"]);
        git(&user, &["config", "user.email", "workflow@example.test"]);
        git(&user, &["config", "commit.gpgsign", "false"]);
        std::fs::write(user.join("a.txt"), "1").unwrap();
        std::fs::write(user.join(".gitignore"), "notes.txt\n").unwrap();
        git(&user, &["add", "."]);
        git(&user, &["commit", "-q", "-m", "base"]);
        let base = git(&user, &["rev-parse", "HEAD"]);
        git(
            &user,
            &["worktree", "add", "-q", "-b", "delivery/x", "../delivery"],
        );
        let delivery = root.path().join("delivery");
        std::fs::write(delivery.join("a.txt"), "2").unwrap();
        std::fs::write(delivery.join("notes.txt"), "delivered").unwrap();
        std::fs::write(delivery.join(".gitignore"), "").unwrap();
        git(&delivery, &["add", "."]);
        git(&delivery, &["commit", "-q", "-m", "delivery"]);
        let commit = git(&delivery, &["rev-parse", "HEAD"]);
        Self { root, base, commit }
    }

    fn user(&self) -> std::path::PathBuf {
        self.root.path().join("user")
    }

    fn git(&self, args: &[&str]) -> String {
        git_output(&self.user(), args).unwrap()
    }

    fn trace(&self) -> std::path::PathBuf {
        self.root.path().join("trace")
    }

    fn spawn(&self) -> std::process::Child {
        use std::io::Write;
        let program = python(super::super::super::delivery_merge::SCRIPT, &[]);
        let mut child = tuic_ipc::process::background_command(&program[0])
            .args(&program[1..])
            .current_dir(self.root.path().join("delivery"))
            .env("GIT_TRACE2_EVENT", self.trace())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let request = json!({
            "identity": {}, "config": {"target_branch": "main"},
            "inputs": {"retries": 2, "candidate": {
                "base": self.base, "commit": self.commit, "ref": "refs/heads/delivery/x",
            }},
        });
        let mut input = child.stdin.take().unwrap();
        input.write_all(request.to_string().as_bytes()).unwrap();
        child
    }

    /// The outcome and the diagnostic.
    fn result(child: std::process::Child) -> (String, String) {
        let output = child.wait_with_output().unwrap();
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let text = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
        (
            text(&result["outcome"]),
            text(&result["data"]["diagnostic"]),
        )
    }

    /// One `git merge` started and ended.
    fn merge_failed_once(&self) -> bool {
        let trace = std::fs::read_to_string(self.trace()).unwrap_or_default();
        let events: Vec<serde_json::Value> = trace
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        events
            .iter()
            .filter(|event| event["event"] == "cmd_name" && event["name"] == "merge")
            .any(|merge| {
                events
                    .iter()
                    .any(|event| event["event"] == "exit" && event["sid"] == merge["sid"])
            })
    }
}

// Catches: a user's ignored file that the merge replaces without a word.
#[test]
fn merge_step_keeps_an_ignored_file_of_the_user_and_names_it() {
    let step = Step::new();
    let notes = step.user().join("notes.txt");
    std::fs::write(&notes, "private").unwrap();
    assert_eq!(step.git(&["status", "--porcelain"]), "");
    let (outcome, reason) = Step::result(step.spawn());
    assert_eq!(outcome, "refused");
    assert!(reason.contains("notes.txt"), "{reason}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "private");
    assert_eq!(step.git(&["rev-parse", "main"]), step.base);
    assert_eq!(step.git(&["status", "--porcelain"]), "");
}

// Catches: a merge option of the user that leaves the delivery staged and the
// target behind, or a refused branch update that hides the staged files.
#[test]
fn merge_step_reports_a_checkout_that_git_left_staged() {
    let step = Step::new();
    step.git(&["config", "branch.main.mergeOptions", "--squash"]);
    assert_eq!(Step::result(step.spawn()), ("merged".into(), String::new()));
    assert_eq!(step.git(&["rev-parse", "main"]), step.commit);
    assert_eq!(step.git(&["status", "--porcelain"]), "");

    for refusal in ["stale lock", "hook"] {
        let step = Step::new();
        if refusal == "hook" {
            hook(
                &step.user(),
                "reference-transaction",
                "[ \"$1\" = prepared ] && grep -q refs/heads/main && exit 1; exit 0",
            );
        } else {
            std::fs::write(step.user().join(".git/refs/heads/main.lock"), "").unwrap();
        }
        let (outcome, reason) = Step::result(step.spawn());
        assert_eq!(outcome, "refused", "{refusal}");
        let left = "main did not move, but Git left the change of this delivery staged in that folder: .gitignore, a.txt, notes.txt";
        assert!(reason.contains(left), "{refusal}: {reason}");
        assert_eq!(step.git(&["rev-parse", "main"]), step.base, "{refusal}");
        assert_eq!(
            step.git(&["diff", "--cached", "--name-only"]),
            ".gitignore\na.txt\nnotes.txt",
            "{refusal}"
        );
    }
}

// Catches: a merge that gives up on a short index lock, or that moves the branch
// to which the user switched while the merge waited.
#[tokio::test]
async fn merge_step_waits_for_the_index_and_moves_only_the_target() {
    for switched in [false, true] {
        let step = Step::new();
        step.git(&["branch", "side"]);
        let lock = step.user().join(".git/index.lock");
        std::fs::write(&lock, "").unwrap();
        let child = step.spawn();
        wait_for("first merge attempt", || step.merge_failed_once()).await;
        if switched {
            step.git(&["symbolic-ref", "HEAD", "refs/heads/side"]);
        }
        std::fs::remove_file(&lock).unwrap();
        assert_eq!(Step::result(child), ("merged".into(), String::new()));
        assert_eq!(step.git(&["rev-parse", "main"]), step.commit);
        assert_eq!(step.git(&["rev-parse", "side"]), step.base);
        assert_eq!(step.git(&["status", "--porcelain"]), "", "{switched}");
    }
}
