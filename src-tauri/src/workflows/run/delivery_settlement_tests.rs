//! An interrupted delivery: a lost result that Git proves, and a bot that settles
//! its own run through the public actions and finishes the same story. Child of
//! `delivery_workspace_tests` for its fixture.
use super::*;

// Catches: a bot that must send the user to the operator UI for its own
// interrupted run, a recovery step that the next call refuses, and a new start
// of the story that the settled run still blocks.
#[tokio::test]
async fn bot_ends_resolves_and_continues_its_own_interrupted_delivery() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let marks = scratch_config();
    let mut commands = commands();
    // The first implementer kills the script that waits for it, then ends.
    commands.implement = python(
        "import os,signal,sys\nsys.stdin.read()\nmark=os.path.join(sys.argv[1],'interrupted')\nif not os.path.exists(mark):\n    open(mark,'w').close()\n    os.kill(os.getppid(),signal.SIGKILL)\n    sys.exit(1)\nopen('alpha.txt','w').write('2')\n",
        &[marks.path().to_str().unwrap()],
    );
    let (mut f, project, path) = setup_two_files_with(&commands);
    // Inspection reads the default run database, so the owner must use it too.
    f.owner = RuntimeOwner::acquire(&crate::db::path(crate::db::WORKFLOW_RUNS_DB)).unwrap();
    f.owner.neutral_host(f.host.clone());
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    *f.owner.state.lock() = Arc::downgrade(&f.state);
    let base = git_output(&path, &["rev-parse", "HEAD"]).unwrap();

    let home = scratch_config();
    let home = home.path().to_str().unwrap();
    crate::config::replace_repositories_for_test(json!({"repos":{&project:{}}})).unwrap();
    let bot = crate::bots::create_at(
        &crate::db::path(crate::db::TUIC_DB),
        serde_json::from_value(json!({
            "name":"Orchestrator", "botType":"orchestrator", "harness":"ego",
            "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
            "repositoryScope":"all_registered_read_write", "workingFolder":home,
            "notesFolder":home, "boundary":"Deliver locally", "triggersPaused":true,
            "contractVersion":"1"
        }))
        .unwrap(),
        1,
    )
    .unwrap();
    let draft = WorkflowStore::open()
        .unwrap()
        .list_neutral_drafts(&project)
        .unwrap()
        .remove(0);
    let limit = crate::bots::DeliveryLimit {
        id: draft.id,
        revision: draft.latest_published_revision,
        ..Default::default()
    };
    crate::bots::set_delivery_limit(&bot.id, &project, Some(limit)).unwrap();

    let act = |action: serde_json::Value| {
        let reply = neutral_action(
            &f.state,
            &project,
            serde_json::from_value(action).unwrap(),
            Some(NativeCaller::Agent(bot.id.clone())),
        )?;
        Ok::<_, String>(serde_json::to_value(reply).unwrap()["value"].clone())
    };
    let story = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let start = |key: &str| {
        let view = act(json!({"action":"start_delivery", "story":story, "key":key})).unwrap();
        view["snapshot"]["run"]["id"].as_str().unwrap().to_owned()
    };
    let id = start("first");
    wait_for("interrupted implementer", || {
        observed("implement")(&f.owner.store.neutral_execution(&id).unwrap())
    })
    .await;

    let inspect = || act(json!({"action":"inspect", "run_id":id})).unwrap();
    let view = inspect();
    assert_eq!(view["snapshot"]["status"]["type"], "running");
    assert_eq!(
        view["progress"]["next_actions"],
        json!(["inspect", "cancel"])
    );
    let recovery = &view["progress"]["recovery"][0];
    assert_eq!(
        recovery["steps"],
        json!(["cancel", "inspect", "resolve_mutation"])
    );
    act(json!({"action":"cancel", "run_id":id, "command_id":"end",
        "expected_sequence":recovery["event_cursor"]}))
    .unwrap();

    let view = inspect();
    assert_eq!(view["snapshot"]["status"]["type"], "cancelled");
    assert_eq!(
        view["progress"]["next_actions"],
        json!(["inspect", "resolve_mutation"])
    );
    let recovery = &view["progress"]["recovery"][0];
    act(
        json!({"action":"resolve_mutation", "run_id":id, "command_id":"settle",
        "expected_sequence":recovery["event_cursor"], "key":recovery["key"],
        "evidence":"The implementer process is gone and its checkout has no change"}),
    )
    .unwrap();
    assert_eq!(inspect()["progress"]["next_actions"], json!(["inspect"]));

    let next = start("second");
    assert_ne!(next, id);
    let run = settled(&f.owner, &next).await;
    assert!(delivered(&run), "{:?}", run.status);
    let commit = outputs(&run, "deliver")["commit"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(head_files(&path, &commit), "alpha.txt");
    assert_eq!(
        git_output(&path, &["rev-parse", &format!("{commit}^")]).unwrap(),
        base
    );
    assert_eq!(git_output(&path, &["rev-parse", "HEAD"]).unwrap(), base);
    assert_eq!(
        f.owner.store.neutral_execution(&id).unwrap().status,
        NeutralStatus::Cancelled
    );
}

/// A delivery whose script is killed while Git moves the delivery branch: in the
/// `committed` state the branch has moved, in the `prepared` state Git gives up.
async fn killed_while_publishing(
    state: &str,
    marks: &Path,
) -> (Fixture, String, std::path::PathBuf, String, String) {
    let mark = marks.to_str().unwrap();
    let (f, project, path) = setup_two_files_with(&Commands {
        implement: python("open('alpha.txt','w').write('2')\n", &[]),
        verify: python("", &[]),
        // The checks move refs too, so the hook waits for the end of the review.
        review: python(
            "import sys\nsys.stdin.read()\nopen(sys.argv[1]+'/reviewed','w').close()\nprint('APPROVE')\n",
            &[mark],
        ),
    });
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    // The parent of the hook is Git; the parent of Git is the script.
    delivery_merge_tests::hook(
        &path,
        "reference-transaction",
        &format!(
            "[ \"$1\" = {state} ] && [ -e {mark}/reviewed ] && [ ! -e {mark}/killed ] || exit 0\ntouch {mark}/killed\nkill -9 $(ps -o ppid= -p $PPID)\nexit 1"
        ),
    );
    let base = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let story = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let id = start(&f.state, &project, &story, "lost");
    wait_for("killed deliver script", || {
        observed("deliver")(&f.owner.store.neutral_execution(&id).unwrap())
    })
    .await;
    assert!(marks.join("killed").exists());
    (f, project, path, base, id)
}

fn delivery_branches(path: &Path) -> Vec<String> {
    let format = "--format=%(objectname) %(refname:short)";
    git_output(path, &["for-each-ref", format, "refs/heads/delivery"])
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

// Catches: a published commit whose lost result makes the bot do the story again,
// so that it has two commits on two branches.
#[tokio::test]
async fn delivery_killed_after_the_commit_is_published_ends_delivered_with_one_commit() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let marks = scratch_config();
    let (f, _, path, base, id) = killed_while_publishing("committed", marks.path()).await;
    let run = settled(&f.owner, &id).await;
    assert!(delivered(&run), "{:?}", run.status);
    let result = super::super::super::delivery_checkout::result(&run).unwrap();
    assert_eq!(
        delivery_branches(&path),
        [format!("{} {}", result.commit, result.branch)]
    );
    let range = format!("{base}..{}", result.branch);
    let commits = git_output(&path, &["rev-list", &range]).unwrap();
    assert_eq!(commits, result.commit);
    assert_eq!(head_files(&path, &result.commit), "alpha.txt");
    let owned = super::super::super::native_fanout::inventory(&f.owner.store, &id).unwrap();
    let checkout = owned[0]["allocation"]["workspace"]["id"].as_str().unwrap();
    let status = || git_output(Path::new(checkout), &["status", "--porcelain"]).unwrap();
    assert_eq!(status(), "");
    // After a restart nobody waits for the script and its index is still old.
    git_output(Path::new(checkout), &["read-tree", &base]).unwrap();
    assert_ne!(status(), "");
    let mut lost = effect_named(&run, "deliver")[0].clone();
    let concluded = lost.observation.take();
    let recovered = f.host.reconcile(lost).await.unwrap();
    assert_eq!(Some(recovered), concluded);
    assert_eq!(status(), "");
}

// Catches: a delivery that counts as done although its commit is on no branch, and
// a recovery that sends the bot to the HEAD of the project folder.
#[tokio::test]
async fn delivery_killed_before_the_commit_is_published_stays_uncertain() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let marks = scratch_config();
    let (f, project, path, base, id) = killed_while_publishing("prepared", marks.path()).await;
    let run = f.owner.store.neutral_execution(&id).unwrap();
    assert_eq!(run.status, NeutralStatus::Running);
    let deliver = effect_named(&run, "deliver")[0];
    assert!(!deliver.settled(), "{:?}", deliver.observation);
    let branches = delivery_branches(&path);
    assert_eq!(branches.len(), 1);
    let branch = branches[0].strip_prefix(&format!("{base} ")).unwrap();

    let story = &run.run.request.inputs["story"]["id"];
    let view = neutral_action(
        &f.state,
        &project,
        serde_json::from_value(json!({"action":"start_delivery", "story":story, "key":"lost"}))
            .unwrap(),
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let view = serde_json::to_value(view).unwrap()["value"].clone();
    assert_eq!(view["snapshot"]["run"]["id"], id);
    let commit = deliver.invocation.inputs["candidate"]["commit"]
        .as_str()
        .unwrap();
    assert_eq!(
        view["progress"]["recovery"][0]["checks"][3],
        format!(
            "Compare the tip of refs/heads/{branch} with {commit}, not the HEAD of the project folder. If they are equal, the commit of this story is already published."
        )
    );
}

/// A delivery that needs two results on separate branches, held while it merges
/// them: Git signs that merge, and the signer waits for the test.
struct HeldMerge {
    f: Fixture,
    project: String,
    path: std::path::PathBuf,
    marks: tempfile::TempDir,
    story: String,
    /// The results of the two dependencies.
    results: Vec<String>,
}

impl HeldMerge {
    async fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let (f, project, path) = setup_two_files_with(&Commands {
            implement: python(delivery_merge_tests::IMPLEMENT, &[]),
            ..commands()
        });
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        *f.owner.state.lock() = Arc::downgrade(&f.state);
        std::fs::write(path.join("user.txt"), "mine").unwrap();
        git_output(&path, &["add", "user.txt"]).unwrap();
        let backend = StoryStore::open().unwrap();
        let plan = backend
            .create_plan(NewPlan {
                project: project.clone(),
                title: "Merge plan".into(),
                source: "plans/delivery.md".into(),
            })
            .unwrap();
        let mut dependencies = Vec::new();
        let mut results = Vec::new();
        for file in ["alpha.txt", "beta.txt"] {
            let title = format!("Set {file} to 2");
            let story = story_in(&backend, plan.id.clone(), &title, file, &[]);
            let run = settled(&f.owner, &start(&f.state, &project, &story, "first")).await;
            let result = super::super::super::delivery_checkout::result(&run);
            results.push(result.expect("delivered dependency").commit);
            dependencies.push(story);
        }
        results.sort();
        let needs: Vec<_> = dependencies.iter().collect();
        let story = story_in(&backend, plan.id, "Set gamma.txt to 2", "gamma.txt", &needs);

        let marks = scratch_config();
        let signer = marks.path().join("signer");
        let folder = marks.path().display();
        std::fs::write(
            &signer,
            format!(
                "#!/bin/sh\ncat > /dev/null\n: > '{folder}/merging'\nn=0\nwhile [ ! -e '{folder}/continue' ] && [ $n -lt 1200 ]; do sleep 0.1; n=$((n+1)); done\necho '-----BEGIN PGP SIGNATURE-----'\necho '-----END PGP SIGNATURE-----'\nprintf '\\n[GNUPG:] SIG_CREATED \\n' >&2\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&signer, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (name, value) in [
            ("gpg.format", "openpgp"),
            ("gpg.program", signer.to_str().unwrap()),
            ("commit.gpgsign", "true"),
        ] {
            git_output(&path, &["config", name, value]).unwrap();
        }
        Self {
            f,
            project,
            path,
            marks,
            story,
            results,
        }
    }

    fn merging(&self) -> bool {
        self.marks.path().join("merging").exists()
    }

    /// Every branch, every checkout, and the branch, index and files of the user.
    fn git_state(&self) -> [String; 5] {
        [
            &["for-each-ref", "refs/heads"][..],
            &["worktree", "list", "--porcelain"],
            &["symbolic-ref", "HEAD"],
            &["write-tree"],
            &["status", "--porcelain", "-uall"],
        ]
        .map(|args| git_output(&self.path, args).unwrap())
    }

    fn implement(&self, run: &str) -> super::super::super::neutral_effects::NeutralEffect {
        let run = self.f.owner.store.neutral_execution(run).unwrap();
        effect_named(&run, "implement")[0].clone()
    }

    /// The merge of the ended run goes on without a user of its result. The story
    /// is then delivered once with a new key.
    async fn finish(&self, ended: &str, before: [String; 5]) {
        assert_eq!(self.git_state(), before);
        git_output(&self.path, &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(self.marks.path().join("continue"), "").unwrap();
        let next = start(&self.f.state, &self.project, &self.story, "second");
        let run = settled(&self.f.owner, &next).await;
        assert!(delivered(&run), "{:?}", run.status);
        let result = super::super::super::delivery_checkout::result(&run).unwrap();
        let parents =
            git_output(&self.path, &["rev-parse", &format!("{}^@", result.base)]).unwrap();
        let mut parents: Vec<_> = parents.lines().map(str::to_owned).collect();
        parents.sort();
        assert_eq!(parents, self.results);

        let owned = super::super::super::native_fanout::inventory(&self.f.owner.store, ended);
        assert_eq!(owned.unwrap(), json!([]));
        let after = self.git_state();
        let kept = before[0].lines().all(|branch| after[0].contains(branch));
        assert!(kept, "a branch moved: {}", after[0]);
        for (index, entry) in [(0, "refs/heads/"), (1, "worktree ")] {
            let count = |state: &[String; 5]| state[index].matches(entry).count();
            assert_eq!(count(&after), count(&before) + 1, "{}", after[index]);
        }
        assert_eq!(after[2..], before[2..]);
    }
}

// Catches: a cancel during the merge of the dependencies that keeps the project
// for a script which never started, or that is followed by a branch and a
// checkout for the cancelled run.
#[tokio::test]
async fn cancel_during_the_dependency_merge_leaves_nothing_and_frees_the_project() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let held = HeldMerge::new().await;
    let before = held.git_state();
    let id = start(&held.f.state, &held.project, &held.story, "first");
    wait_for("dependency merge", || held.merging()).await;

    // A progress event may move the sequence between the read and the cancel.
    wait_for("cancel", || {
        let run = held.f.owner.store.neutral_execution(&id).unwrap();
        let cancel = NeutralAction::Cancel {
            run_id: id.clone(),
            command_id: "cancel".into(),
            expected_sequence: run.sequence,
        };
        let caller = Some(NativeCaller::Owner);
        neutral_action(&held.f.state, &held.project, cancel, caller).is_ok()
    })
    .await;
    let run = settled(&held.f.owner, &id).await;
    assert_eq!(run.status, NeutralStatus::Cancelled);
    wait_for("the step that never started", || {
        held.implement(&id).settled()
    })
    .await;

    held.finish(&id, before).await;

    // A run of an older build has no ledger entry either, and its script may have
    // worked in the project folder.
    let mut older = held.implement(&id);
    older.observation = None;
    let seen = held.f.host.cancel(older).await.unwrap();
    let seen = serde_json::to_value(seen).unwrap();
    assert_eq!(seen["outcome"]["type"], "uncertain", "{seen}");
}

// Catches: a restart during the merge of the dependencies after which the run
// waits for an operator to resolve a script that never started.
#[tokio::test]
async fn restart_during_the_dependency_merge_ends_the_run_and_says_how_to_start_again() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let held = HeldMerge::new().await;
    let before = held.git_state();
    let owner = &held.f.owner;
    let id = start_unbound(&held.f, &held.project, &held.story, "first");
    let notify = Arc::new(Notify::new());
    wait_for("dependency merge", || {
        let run = owner.store.neutral_execution(&id).unwrap();
        let in_flight = |effect: &super::super::super::neutral_effects::NeutralEffect| {
            effect.dispatched && effect.observation.is_none()
        };
        if !run.effects.values().any(in_flight) {
            let (snapshot, _) = owner.drive_neutral_turn(&id).unwrap();
            owner.dispatch_neutral(&snapshot, &notify).unwrap();
        }
        held.merging()
    })
    .await;

    // The new process has the ledger, but not the task that waits for the checkout.
    for (_, task) in owner.neutral_effect_tasks.lock().drain() {
        task.abort();
    }
    owner.neutral_effect_calls.lock().clear();
    held.f.state.workflow_runtime.wake(&id);
    let run = settled(owner, &id).await;
    assert_eq!(
        run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    assert_eq!(
        super::super::super::delivery_checkout::stop_reason(&run).as_deref(),
        Some(
            "the delivery checkout creation was interrupted; start the story again with a new key"
        )
    );

    held.finish(&id, before).await;

    // A run of an older build has no ledger entry either, and its script may have
    // worked in the project folder.
    let mut older = held.implement(&id);
    older.observation = None;
    let seen = held.f.host.reconcile(older).await.unwrap();
    let seen = serde_json::to_value(seen).unwrap();
    assert_eq!(seen["outcome"]["type"], "uncertain", "{seen}");
}
