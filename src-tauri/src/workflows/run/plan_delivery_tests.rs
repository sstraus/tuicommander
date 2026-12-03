//! Plan and story delivery through the public start, the production script
//! adapter and real Git. Only the agent commands are local test programs.
use super::native_host::NativeHost;
use super::native_test_support::Fixture;
use super::neutral_execution::{NeutralExecution, NeutralStatus};
use super::neutral_runtime::NeutralHost;
use super::plan_delivery::{Commands, install, story_input};
use super::runtime::RuntimeOwner;
use super::{NativeCaller, NativeContext, check::git_output};
use crate::stories::{NewPlan, NewStory, StoryOrigin, StoryStore};
use crate::workflows::WorkflowStore;
use crate::workflows::catalog::ReusableTarget;
use crate::workflows::command::Invocation;
use crate::workflows::neutral_api::{model::NeutralAction, neutral_action};
use crate::workflows::neutral_host::NeutralCatalogHost;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// Writes feature.txt: "fixed" once the prompt carries correction findings
/// (or always with `fixed` as the second argument), and counts its calls.
const IMPLEMENT: &str = "import sys\np=sys.stdin.read()\nopen(sys.argv[1],'a').write('call\\n')\nok=len(sys.argv)>2 or 'previous attempt was rejected' in p\nopen('feature.txt','w').write('fixed' if ok else 'broken')\n";
const VERIFY: &str = "import sys\nsys.exit(0 if open('feature.txt').read()=='fixed' else 1)\n";

fn python(script: &str, args: &[&str]) -> Vec<String> {
    let program = if cfg!(windows) { "python" } else { "python3" };
    [program, "-c", script]
        .into_iter()
        .chain(args.iter().copied())
        .map(String::from)
        .collect()
}

fn commands(log: &Path, fixed: bool) -> Commands {
    let log = log.to_str().unwrap();
    let args = if fixed { vec![log, "fixed"] } else { vec![log] };
    Commands {
        implement: python(IMPLEMENT, &args),
        verify: python(VERIFY, &[]),
        review: python("print('APPROVE')", &[]),
    }
}

fn calls(log: &Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |s| s.lines().count())
}

fn commit_count(path: &Path) -> u32 {
    git_output(path, &["rev-list", "--count", "HEAD"])
        .unwrap()
        .parse()
        .unwrap()
}

fn story(project: &str) -> String {
    let backend = StoryStore::open().unwrap();
    let plan = backend
        .create_plan(NewPlan {
            project: project.into(),
            title: "Delivery plan".into(),
            source: "plans/delivery.md".into(),
        })
        .unwrap();
    backend
        .create_story(NewStory {
            plan_id: plan.id,
            title: "Write the feature file".into(),
            criteria: vec!["feature.txt says fixed".into()],
            priority: 2,
            story_type: None,
            origin: StoryOrigin::Native,
            file_scope: vec![],
        })
        .unwrap()
        .id
}

fn install_with(f: &Fixture, project: &str, commands: &Commands) {
    let installed = f.host.catalog(project).unwrap();
    let registry = f.host.registry();
    let context = f.host.publication_context(project).unwrap();
    install(
        &WorkflowStore::open().unwrap(),
        project,
        &installed,
        &registry,
        context.as_ref(),
        commands,
        || Ok(super::plan_delivery::ScriptSource::Packaged(test_scripts())),
    )
    .unwrap();
}

fn start(state: &Arc<crate::state::AppState>, project: &str, story: &str, key: &str) -> String {
    let reply = neutral_action(
        state,
        project,
        NeutralAction::StartDelivery {
            story: story.into(),
            key: key.into(),
        },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let reply = serde_json::to_value(reply).unwrap();
    reply["value"]["snapshot"]["run"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Outer hang bound only; every script has its own smaller process timeout.
async fn settled(owner: &RuntimeOwner, id: &str) -> NeutralExecution {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let changed = owner.neutral_effect_updates.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let snapshot = owner.store.neutral_execution(id).unwrap();
            if snapshot.status != NeutralStatus::Running {
                return snapshot;
            }
            changed.await;
        }
    })
    .await
    .expect("delivery run settles")
}

fn delivered(run: &NeutralExecution) -> bool {
    run.status
        == NeutralStatus::Completed {
            outcome: "delivered".into(),
        }
}

/// Call with the config directory override held, so every store is scratch.
fn setup() -> (Fixture, String) {
    let mut f = Fixture::new();
    let path = f.context.workspace_path().to_owned();
    f.context = NativeContext::capture_project(&f.state, NativeCaller::Owner, &path).unwrap();
    let project = path.to_string_lossy().into_owned();
    (f, project)
}

fn scratch_config() -> tempfile::TempDir {
    tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap()
}

// A partial/tampered package must fail before saving any descriptor. A
// previously published graph must not re-read that package on reinstall.
#[test]
fn delivery_install_preflights_resources_but_never_reloads_a_publication() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    let installed = f.host.catalog(&project).unwrap();
    let registry = f.host.registry();
    let context = f.host.publication_context(&project).unwrap();
    let store = WorkflowStore::open().unwrap();
    let staged = scratch_config();
    let scripts = staged
        .path()
        .join("resources/workflow-scripts/plan-delivery");
    std::fs::create_dir_all(&scripts).unwrap();
    let install_from_stage = || {
        install(
            &store,
            &project,
            &installed,
            &registry,
            context.as_ref(),
            &Commands::default(),
            || {
                Ok(super::plan_delivery::ScriptSource::Packaged(
                    scripts.clone(),
                ))
            },
        )
    };
    for name in ["implement", "verify", "review", "deliver"] {
        std::fs::copy(
            test_scripts().join(format!("{name}.py")),
            scripts.join(format!("{name}.py")),
        )
        .unwrap();
    }
    std::fs::write(scripts.join("deliver.py"), "raise SystemExit(1)\n").unwrap();
    let error = install_from_stage().unwrap_err();
    assert!(
        error.contains("deliver.py") && error.contains("version 1"),
        "{error}"
    );
    assert_eq!(
        store.list_neutral_drafts(&project).unwrap(),
        [] as [crate::workflows::neutral_api::model::NeutralDraft; 0]
    );
    assert!(
        !store
            .build_project_catalog(&project, &installed, &registry)
            .unwrap()
            .descriptors()
            .any(|op| op.id.namespace == "delivery")
    );
    std::fs::copy(
        test_scripts().join("deliver.py"),
        scripts.join("deliver.py"),
    )
    .unwrap();
    let draft = install_from_stage().unwrap();
    std::fs::remove_dir_all(&scripts).unwrap();
    assert_eq!(install_from_stage().unwrap(), draft);
}

fn test_scripts() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/workflow-scripts/plan-delivery")
}

// Catches: changing a version-1 descriptor pin by extracting Python bytes,
// or omitting a required file from the desktop bundle's resource list.
#[test]
fn desktop_plan_delivery_resources_match_the_saved_v1_script_bytes() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(crate_root.join("tauri.conf.json")).unwrap())
            .unwrap();
    let resources = config["bundle"]["resources"].as_array().unwrap();
    let legacy_sha256 = [
        (
            "implement",
            "6804f3dfaebb28f3b07e25bf88b55a39ab665cc9f100f6449d8cad6edf7f9dd9",
        ),
        (
            "verify",
            "e42b8697392597b97a7590eac2f6ecb6d3d6cbf06bef321f3404a2178e598bf7",
        ),
        (
            "review",
            "55d914a95d13ae05b7434ca32012655422207db879e4c89d33ed69378da4dbef",
        ),
        (
            "deliver",
            "2abdd0009ec5d47b8415134aee3674e0b55ae0acbfa62f8ea807ae6efb1b6b1f",
        ),
    ];
    let operations = super::plan_delivery::operations(
        "/project",
        &super::plan_delivery::ScriptSource::Packaged(test_scripts()),
    )
    .unwrap();
    assert_eq!(operations.len(), legacy_sha256.len());
    for (name, digest) in legacy_sha256 {
        use sha2::{Digest, Sha256};
        let descriptor = operations.iter().find(|op| op.id.name == name).unwrap();
        assert_eq!(descriptor.id.version, 1);
        let path = format!("resources/workflow-scripts/plan-delivery/{name}.py");
        assert!(resources.contains(&json!(path)), "not bundled: {path}");
        let Some(ReusableTarget::Script {
            invocation: Invocation::Shell { script, .. },
        }) = &descriptor.target
        else {
            panic!("not a pinned Python operation: {path}");
        };
        let source = std::fs::read(crate_root.join(&path)).unwrap();
        assert_eq!(source, script.as_bytes(), "{path}");
        assert_eq!(hex::encode(Sha256::digest(&source)), digest, "{path}");
    }
}

// Catches: upgrading the root install to a later saved operation just because
// its name matches. A fresh start (no previous request) must run the existing
// publication with its pinned bytes, not the poison in a later version.
#[tokio::test]
async fn published_delivery_still_executes_its_pin_after_a_conflicting_later_version_is_saved() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    install_with(&f, &project, &commands(&log, true));
    let store = WorkflowStore::open().unwrap();
    let installed = f.host.catalog(&project).unwrap();
    let registry = f.host.registry();
    let catalog = store
        .build_project_catalog(&project, &installed, &registry)
        .unwrap();
    let original = store.list_neutral_drafts(&project).unwrap().pop().unwrap();
    let mut conflicting = super::plan_delivery::operations(
        &project,
        &super::plan_delivery::ScriptSource::Packaged(test_scripts()),
    )
    .unwrap()
    .into_iter()
    .find(|op| op.id.name == "deliver")
    .unwrap();
    let v1 = conflicting.id.clone();
    assert_eq!(catalog.get(&v1), Some(&conflicting));
    let pinned = catalog.pin(&v1).unwrap();
    conflicting.id.version = 2;
    let Some(ReusableTarget::Script {
        invocation: Invocation::Shell { script, .. },
    }) = &mut conflicting.target
    else {
        panic!("deliver must use a pinned shell invocation");
    };
    *script = "raise SystemExit('wrong script version')\n".into();
    let v2 = conflicting.id.clone();
    store
        .save_reusable_operation(&project, 1, conflicting, &catalog, &registry)
        .unwrap();
    drop(store);

    let before = commit_count(&path);
    let story = story(&project);
    let run = settled(&f.owner, &start(&f.state, &project, &story, "v1-upgrade")).await;
    assert!(delivered(&run), "{:?}", run.status);
    assert_eq!(calls(&log), 1);
    assert_eq!(commit_count(&path), before + 1);
    assert!(
        run.effects
            .values()
            .any(|effect| effect.invocation.descriptor.id == v1)
    );
    let store = WorkflowStore::open().unwrap();
    let catalog = store
        .build_project_catalog(&project, &installed, &registry)
        .unwrap();
    assert_eq!(catalog.pin(&v1).unwrap(), pinned);
    assert_ne!(catalog.pin(&v2).unwrap().sha256, pinned.sha256);
    assert_eq!(
        store.get_neutral_draft(&project, &original.id).unwrap(),
        original
    );
}

// Catches: delivery past a failed gate. A failed verification must run the
// implementer again with the findings, and only a passing attempt commits.
#[tokio::test]
async fn failed_verification_loops_to_correction_before_one_delivery() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    install_with(&f, &project, &commands(&log, false));
    let story = story(&project);
    let before = commit_count(&path);
    let run = settled(&f.owner, &start(&f.state, &project, &story, "first")).await;
    assert!(delivered(&run), "{:?}", run.status);
    assert_eq!(calls(&log), 2, "the failed attempt was corrected once");
    assert_eq!(commit_count(&path), before + 1);
    assert_eq!(
        git_output(&path, &["show", "HEAD:feature.txt"]).unwrap(),
        "fixed"
    );
    let runs = neutral_action(
        &f.state,
        &project,
        NeutralAction::DeliveryRuns { story },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let runs = serde_json::to_value(runs).unwrap();
    assert_eq!(runs["value"][0]["run_id"], json!(run.run.id));
    assert_eq!(runs["value"][0]["key"], json!("first"));
}

// Catches: the deliver step sweeping unrelated files (git add -A): an
// untracked file that existed before the run must stay out of the commit.
#[tokio::test]
async fn untracked_file_present_before_the_run_stays_out_of_the_delivered_commit() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    install_with(&f, &project, &commands(&log, false));
    let story = story(&project);
    std::fs::write(path.join("local-notes.txt"), "not part of the story").unwrap();
    let run = settled(&f.owner, &start(&f.state, &project, &story, "untracked")).await;
    assert!(delivered(&run), "{:?}", run.status);
    let committed = git_output(&path, &["show", "--name-only", "--format=", "HEAD"]).unwrap();
    assert_eq!(committed.trim(), "feature.txt");
    assert_eq!(
        git_output(&path, &["status", "--porcelain"])
            .unwrap()
            .trim(),
        "?? local-notes.txt"
    );
}

// Catches: delivery past a failed gate when the correction budget runs out:
// an exhausted loop must end blocked with no commit at all.
#[tokio::test]
async fn verification_that_never_passes_ends_blocked_without_a_commit() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    let mut never = commands(&log, false);
    never.verify = python("import sys\nsys.exit(1)\n", &[]);
    install_with(&f, &project, &never);
    let story = story(&project);
    let before = commit_count(&path);
    let run = settled(&f.owner, &start(&f.state, &project, &story, "never")).await;
    assert_eq!(
        run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    assert_eq!(calls(&log), 3, "every attempt of the bounded loop ran");
    assert_eq!(commit_count(&path), before);
    assert!(
        run.effects
            .values()
            .all(|e| e.invocation.descriptor.id.name != "deliver")
    );
}

/// Drive one owner by hand until `stop` holds, as the actor would.
async fn drive_until(
    owner: &Arc<RuntimeOwner>,
    id: &str,
    stop: impl Fn(&NeutralExecution) -> bool,
) -> NeutralExecution {
    for _ in 0..200 {
        let (snapshot, _) = owner.drive_neutral_turn(id).unwrap();
        if stop(&snapshot) {
            return snapshot;
        }
        assert_eq!(snapshot.status, NeutralStatus::Running);
        let notify = Arc::new(Notify::new());
        assert!(
            owner.dispatch_neutral(&snapshot, &notify).unwrap(),
            "run stalled"
        );
        let after = owner.store.neutral_execution(id).unwrap();
        if after
            .effects
            .values()
            .any(|e| e.dispatched && e.observation.is_none())
        {
            notify.notified().await;
        }
    }
    panic!("stop condition not reached");
}

/// Start a delivery run without an actor and bind the caller, so the test
/// owns the interleaving through `drive_until`.
fn start_unbound(f: &Fixture, project: &str, story: &str, key: &str) -> String {
    let store = WorkflowStore::open().unwrap();
    let draft = store
        .list_neutral_drafts(project)
        .unwrap()
        .into_iter()
        .find(|d| d.name == super::plan_delivery::NAME)
        .unwrap();
    let request: super::neutral::NeutralStartRequest = serde_json::from_value(json!({
        "publication": {"project": project, "id": draft.id, "revision": draft.latest_published_revision},
        "request_id": format!("{}{story}:{key}", super::plan_delivery::RUN_PREFIX),
        "inputs": {"story": story_input(project, story).unwrap()},
        "subject": {"workspace": {"reference": "workspace", "id": project}},
        "limits": {"max_activations": 200, "max_concurrency": 1, "max_duration_ms": 86_400_000},
    }))
    .unwrap();
    let installed = f.host.catalog(project).unwrap();
    let registry = f.host.registry();
    let catalog = store
        .build_project_catalog(project, &installed, &registry)
        .unwrap();
    let run = f
        .owner
        .start_neutral(&store, &request, &catalog, &registry.available_handlers())
        .unwrap();
    f.host
        .bind_run(&f.owner.store, &run.id, f.context.clone())
        .unwrap();
    run.id
}

// Catches: double delivery after restart, and a restarted owner failing the
// next step of an unbound run instead of resuming it at its recorded node.
#[tokio::test]
async fn restarted_owner_resumes_the_run_without_repeating_a_committed_effect() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    install_with(&f, &project, &commands(&log, true));
    let story = story(&project);
    let before = commit_count(&path);
    let run_id = start_unbound(&f, &project, &story, "resume");
    let run = f.owner.store.neutral_execution(&run_id).unwrap().run;
    let implemented = |s: &NeutralExecution| {
        s.effects
            .values()
            .any(|e| e.invocation.descriptor.id.name == "implement" && e.observation.is_some())
    };
    drive_until(&f.owner, &run.id, implemented).await;
    assert_eq!(calls(&log), 1);

    // Restart: a new owner and a new host with no caller binding.
    let Fixture {
        dir, state, owner, ..
    } = f;
    drop(owner);
    let owner = RuntimeOwner::acquire(&dir.path().join("runs.sqlite3")).unwrap();
    let host = NativeHost::install(&state).unwrap();
    owner.neutral_host(host.clone());
    state.workflow_runtime.attach_owner(owner.clone());
    assert!(!host.bound(&run.id));
    // Recovery wakes every run. Unbound, it must wait rather than fail a step.
    let wake = Arc::new(Notify::new());
    let waiting = super::neutral_runtime::actor(Arc::downgrade(&owner), &run.id, &wake);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), waiting)
            .await
            .is_err(),
        "the unbound run ended: {:?}",
        owner.store.neutral_execution(&run.id).unwrap().status
    );
    assert_eq!(
        owner.store.neutral_execution(&run.id).unwrap().status,
        NeutralStatus::Running
    );

    // Resume: the same story and key rebinds the caller and continues.
    assert_eq!(start(&state, &project, &story, "resume"), run.id);
    let finished = settled(&owner, &run.id).await;
    assert!(delivered(&finished), "{:?}", finished.status);
    assert_eq!(
        calls(&log),
        1,
        "the committed implement effect never repeats"
    );
    assert_eq!(commit_count(&path), before + 1);
    let delivers = finished
        .effects
        .values()
        .filter(|e| e.invocation.descriptor.id.name == "deliver")
        .count();
    assert_eq!(delivers, 1);
}

#[path = "delivery_regression_tests.rs"]
mod delivery_regression_tests;
#[path = "delivery_workspace_tests.rs"]
mod delivery_workspace_tests;

// Catches first-use reusable-operation conflicts refusing valid story deliveries.
#[test]
fn concurrent_first_deliveries_share_publication_and_workspace_hold() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let story_ids = [story(&project), story(&project), story(&project)];
    let workflows = WorkflowStore::open().unwrap();
    assert_eq!(
        workflows.list_neutral_drafts(&project).unwrap(),
        [] as [crate::workflows::neutral_api::model::NeutralDraft; 0]
    );

    // Enter this runtime without driving it: admission can queue actors, but no
    // implementer, verifier or reviewer runs during the test.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let replies = std::thread::scope(|scope| {
        let (arrived, arrivals) = std::sync::mpsc::channel();
        let mut workers = Vec::new();
        let mut releases = Vec::new();
        for story_id in &story_ids {
            let (release, wait) = std::sync::mpsc::channel();
            releases.push(release);
            let arrived = arrived.clone();
            let state = &f.state;
            let project = &project;
            let runtime = runtime.handle();
            workers.push(scope.spawn(move || {
                let _runtime = runtime.enter();
                super::neutral_api::BEFORE_DELIVERY_INSTALL.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        arrived.send(()).unwrap();
                        wait.recv().expect("release from test");
                    }));
                });
                neutral_action(
                    state,
                    project,
                    NeutralAction::StartDelivery {
                        story: story_id.clone(),
                        key: "first-start".into(),
                    },
                    Some(NativeCaller::Owner),
                )
            }));
        }
        for _ in &story_ids {
            arrivals
                .recv_timeout(Duration::from_secs(10))
                .expect("each first start is ready to install");
        }
        for release in releases {
            release.send(()).unwrap();
        }
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });

    let run_ids: Vec<_> = replies
        .into_iter()
        .map(|reply| {
            let reply = serde_json::to_value(reply.expect("first delivery is admitted")).unwrap();
            reply["value"]["snapshot"]["run"]["id"]
                .as_str()
                .expect("run ID")
                .to_owned()
        })
        .collect();
    assert_eq!(
        run_ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    let runs: Vec<_> = run_ids
        .iter()
        .map(|id| f.owner.store.neutral_run(id).unwrap())
        .collect();
    let pinned = &runs[0].request.publication;
    let drafts = workflows.list_neutral_drafts(&project).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].id, pinned.id);
    assert_eq!(drafts[0].latest_published_revision, pinned.revision);
    for (run, story_id) in runs.iter().zip(story_ids) {
        assert_eq!(&run.request.publication, pinned);
        assert_eq!(run.request.inputs["story"]["id"], story_id);
        let implement = run
            .closure
            .descriptors
            .iter()
            .find(|d| d.id.name == "implement")
            .expect("pinned implement operation");
        let policy = implement.config.fields["script"]
            .default
            .as_ref()
            .expect("script policy");
        assert_eq!(
            policy["resources"],
            json!([format!("plan-delivery:workspace:{project}")])
        );
        assert_eq!(policy["hold_resources_for_run"], true);
    }
}

// Catches a new request selecting an unverified legacy script, or a refusal
// rewriting the publication already pinned by an existing request.
#[test]
fn new_delivery_refuses_unmarked_legacy_without_changing_retained_run() {
    use crate::workflows::{catalog::ReusableTarget, command::Invocation};

    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let workflows = WorkflowStore::open().unwrap();
    let installed = f.host.catalog(&project).unwrap();
    let registry = f.host.registry();
    install_legacy(&f, &project, &workflows);
    install_with(&f, &project, &Commands::default());
    let previous = workflows
        .list_neutral_drafts(&project)
        .unwrap()
        .into_iter()
        .find(|draft| draft.latest_published_revision > 0)
        .expect("existing published delivery");

    // Model a run admitted before the upgrade. On this runtime the actors
    // scheduled by StartDelivery will not be polled, so no script can run.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _runtime = runtime.enter();
    let story = story(&project);
    let run_id = start_unbound(&f, &project, &story, "retained");
    let retained = f.owner.store.neutral_run(&run_id).unwrap();
    assert_eq!(retained.request.publication.id, previous.id);
    assert_eq!(
        retained.request.publication.revision,
        previous.latest_published_revision
    );
    assert!(retained.closure.descriptors.iter().any(|descriptor| {
        descriptor.id.name == "deliver"
            && matches!(&descriptor.target,
                Some(ReusableTarget::Script { invocation: Invocation::Shell { script, .. } })
                    if script.contains("# legacy delivery fixture"))
    }));

    let error = match neutral_action(
        &f.state,
        &project,
        NeutralAction::StartDelivery {
            story: story.clone(),
            key: "fresh".into(),
        },
        Some(NativeCaller::Owner),
    ) {
        Ok(_) => panic!("fresh delivery admitted an unmarked legacy publication"),
        Err(error) => error,
    };
    assert!(
        error.contains("legacy delivery publication does not pin the current candidate scripts"),
        "{error}"
    );
    let prefix = format!("{}{story}:", super::plan_delivery::RUN_PREFIX);
    assert_eq!(
        f.owner
            .store
            .neutral_runs_with_request_prefix(&project, &prefix)
            .unwrap(),
        vec![(run_id.clone(), format!("{prefix}retained"))]
    );
    assert_eq!(start(&f.state, &project, &story, "retained"), run_id);
    assert_eq!(f.owner.store.neutral_run(&run_id).unwrap(), retained);
    assert_eq!(
        workflows.list_neutral_drafts(&project).unwrap(),
        vec![previous.clone()]
    );
    let current = workflows
        .build_project_catalog(&project, &installed, &registry)
        .unwrap();
    let publication = workflows
        .get_neutral_publication(
            &project,
            &previous.id,
            previous.latest_published_revision,
            &current,
            &registry.available_handlers(),
        )
        .unwrap();
    assert_eq!(publication, retained.closure.root);
}

// Catches: a published graph routes an exhausted verification loop to deliver,
// which commits a candidate that the real verifier rejected.
#[tokio::test]
async fn customized_delivery_cannot_commit_after_failed_verification() {
    use crate::workflows::neutral_admission::NeutralAdmissionService;

    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    let mut never = commands(&log, false);
    never.verify = python("import sys\nsys.exit(1)\n", &[]);
    install_with(&f, &project, &never);

    let store = WorkflowStore::open().unwrap();
    let draft = store
        .list_neutral_drafts(&project)
        .unwrap()
        .into_iter()
        .find(|draft| draft.name == super::plan_delivery::NAME)
        .unwrap();
    let mut definition = serde_json::to_value(&draft.definition).unwrap();
    definition["control"]["edges"]["correction"]["exhausted"] = json!("deliver");
    let draft = store
        .update_neutral_draft(
            &project,
            &draft.id,
            draft.revision,
            draft.name.clone(),
            serde_json::from_value(definition).unwrap(),
            draft.editor.clone(),
        )
        .unwrap();
    let registry = f.host.registry();
    let installed = f.host.catalog(&project).unwrap();
    let catalog = store
        .build_project_catalog(&project, &installed, &registry)
        .unwrap();
    let context = f.host.publication_context(&project).unwrap();
    let publication = NeutralAdmissionService {
        store: &store,
        catalog: &catalog,
        registry: &registry,
    }
    .publish_draft(Some(context.as_ref()), &draft)
    .unwrap();

    let before = git_output(&path, &["rev-parse", "HEAD"]).unwrap();
    let run = settled(
        &f.owner,
        &start(&f.state, &project, &story(&project), "failed-custom-graph"),
    )
    .await;
    assert_eq!(run.run.request.publication.revision, publication.revision);
    assert_eq!(
        calls(&log),
        3,
        "the verifier failure exhausted the correction loop"
    );
    assert_eq!(git_output(&path, &["rev-parse", "HEAD"]).unwrap(), before);
    assert_eq!(
        run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    assert_eq!(
        std::fs::read_to_string(path.join("feature.txt")).unwrap(),
        "fixed"
    );
}

// Catches: generic Start claiming a new delivery key, or the reservation
// check preventing an exact retry of an already recorded request.
#[test]
fn generic_start_cannot_create_a_delivery_key_but_can_replay_a_receipt() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    install_with(&f, &project, &Commands::default());
    let story = story(&project);
    let run_id = start_unbound(&f, &project, &story, "retained");
    let retained = f.owner.store.neutral_run(&run_id).unwrap();

    // The real admission path can queue actors, but never poll them here.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _runtime = runtime.enter();
    let generic = |request| {
        neutral_action(
            &f.state,
            &project,
            NeutralAction::Start { request },
            Some(NativeCaller::Owner),
        )
    };
    let replay = serde_json::to_value(generic(retained.request.clone()).unwrap()).unwrap();
    assert_eq!(replay["value"]["snapshot"]["run"]["id"], run_id);
    assert_eq!(f.owner.store.neutral_run(&run_id).unwrap(), retained);

    let prefix = format!("{}{story}:", super::plan_delivery::RUN_PREFIX);
    let mut fresh = retained.request.clone();
    fresh.request_id = format!("{prefix}fresh");
    let error = match generic(fresh) {
        Ok(_) => panic!("generic Start created a new run with a reserved delivery key"),
        Err(error) => error,
    };
    assert!(error.contains("reserved for StartDelivery"), "{error}");
    assert_eq!(
        f.owner
            .store
            .neutral_runs_with_request_prefix(&project, &prefix)
            .unwrap(),
        vec![(run_id.clone(), format!("{prefix}retained"))]
    );
    assert_eq!(start(&f.state, &project, &story, "retained"), run_id);
    assert_eq!(f.owner.store.neutral_run(&run_id).unwrap(), retained);

    let mut ordinary = retained.request.clone();
    ordinary.request_id = "ordinary-generic-start".into();
    let reply = serde_json::to_value(generic(ordinary).unwrap()).unwrap();
    let ordinary_id = reply["value"]["snapshot"]["run"]["id"].as_str().unwrap();
    assert_ne!(ordinary_id, run_id);

    let delivery_id = start(&f.state, &project, &story, "fresh");
    assert_ne!(delivery_id, run_id);
    let delivery = f.owner.store.neutral_run(&delivery_id).unwrap();
    assert_eq!(delivery.request.request_id, format!("{prefix}fresh"));
}

/// An installation saved before the candidate-tree scripts: the same version 1
/// IDs, published with a deliver script that is not the current candidate.
fn install_legacy(f: &Fixture, project: &str, store: &WorkflowStore) {
    use crate::workflows::neutral_admission::NeutralAdmissionService;
    let installed = f.host.catalog(project).unwrap();
    let registry = f.host.registry();
    let context = f.host.publication_context(project).unwrap();
    let catalog = || {
        store
            .build_project_catalog(project, &installed, &registry)
            .unwrap()
    };
    let operations = super::plan_delivery::operations(
        project,
        &super::plan_delivery::ScriptSource::Packaged(test_scripts()),
    )
    .unwrap();
    for mut operation in operations {
        if operation.id.name == "deliver" {
            let Some(ReusableTarget::Script {
                invocation: Invocation::Shell { script, .. },
            }) = &mut operation.target
            else {
                panic!("expected deliver script");
            };
            script.push_str("\n# legacy delivery fixture\n");
        }
        store
            .save_reusable_operation(project, 0, operation, &catalog(), &registry)
            .unwrap();
    }
    let child = NeutralAdmissionService {
        store,
        catalog: &catalog(),
        registry: &registry,
    }
    .publish(
        Some(context.as_ref()),
        project,
        "delivery-attempt",
        0,
        super::plan_delivery::attempt(&Commands::default()).unwrap(),
    )
    .unwrap();
    let subflow = super::plan_delivery::subflow(&child).unwrap();
    store
        .save_reusable_operation(project, 0, subflow, &catalog(), &registry)
        .unwrap();
    let draft = store
        .create_neutral_draft(
            project,
            super::plan_delivery::NAME.into(),
            super::plan_delivery::root().unwrap(),
            Default::default(),
        )
        .unwrap();
    NeutralAdmissionService {
        store,
        catalog: &catalog(),
        registry: &registry,
    }
    .publish_draft(Some(context.as_ref()), &draft)
    .unwrap();
}
