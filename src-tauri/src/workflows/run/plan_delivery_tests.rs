//! Plan and story delivery through the public start, the production script
//! adapter and real Git. Only the agent commands are local test programs.
use super::native_test_support::Fixture;
use super::neutral_execution::{NeutralExecution, NeutralStatus};
use super::neutral_runtime::NeutralHost;
use super::plan_delivery::{Commands, Settings, install, story_input};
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
#[cfg(unix)]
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
        Settings {
            commands,
            target: None,
            publish: false,
        },
        true,
    )
    .unwrap();
}

fn start(state: &Arc<crate::state::AppState>, project: &str, story: &str, key: &str) -> String {
    let reply = neutral_action(
        state,
        project,
        NeutralAction::StartDelivery {
            publish: None,
            pull_request: None,
            target_branch: None,
            verify_command: None,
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

// Catches: the embedded script text drifting from the packaged file, or a required
// file missing from the desktop bundle's resource list.
#[test]
fn desktop_plan_delivery_resources_match_the_embedded_scripts() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(crate_root.join("tauri.conf.json")).unwrap())
            .unwrap();
    let resources = config["bundle"]["resources"].as_array().unwrap();
    let mut operations = super::plan_delivery::operations("/project").unwrap();
    assert_eq!(operations.len(), 4);
    operations.push(super::delivery_merge::operation("/project").unwrap());
    for name in ["implement", "verify", "review", "deliver", "merge"] {
        let descriptor = operations.iter().find(|op| op.id.name == name).unwrap();
        assert_eq!(descriptor.id.version, 1);
        let path = format!("resources/workflow-scripts/plan-delivery/{name}.py");
        assert!(resources.contains(&json!(path)), "not bundled: {path}");
        let Some(ReusableTarget::Script {
            invocation: Invocation::Shell { script, .. },
        }) = &descriptor.target
        else {
            panic!("not a Python operation: {path}");
        };
        let source = std::fs::read(crate_root.join(&path)).unwrap();
        assert_eq!(source, script.as_bytes(), "{path}");
    }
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
    never.verify = python("import sys\nprint('1 test failed')\nsys.exit(1)\n", &[]);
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
    assert_eq!(
        super::delivery_checkout::stop_reason(&run).as_deref(),
        Some("The tests did not pass: 1 test failed")
    );
    assert_eq!(calls(&log), 3, "every attempt of the bounded loop ran");
    assert_eq!(commit_count(&path), before);
    assert!(
        run.effects
            .values()
            .all(|e| e.invocation.descriptor.id.name != "deliver")
    );
}

// Catches: a blocked delivery that only the bot conversation reports, an item
// that a dismissal, a newer delivery or a finished story leaves open, and an
// item for a delivered or cancelled run.
#[tokio::test]
async fn blocked_delivery_opens_one_item_until_it_is_dismissed_replaced_or_done() {
    use crate::stories::{StoryCommand, StoryStatus};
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
    let items = || f.owner.store.attention_items().unwrap();

    let first = settled(&f.owner, &start(&f.state, &project, &story, "first")).await;
    let shown = items();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, format!("workflow:{}", first.run.id));
    assert_eq!(
        shown[0].kind,
        crate::boss_attention::AttentionKind::DeliveryBlocked
    );
    assert_eq!(shown[0].title, "Write the feature file");
    assert_eq!(shown[0].detail, "Last failed step: verify");
    assert_eq!(shown[0].project, project);
    assert_eq!(shown[0].story.as_ref().unwrap().id, story);
    let ended = f.owner.store.neutral_events_after(&first.run.id, 0, 500);
    let ended = ended.unwrap().last().unwrap().at_ms;
    assert_eq!(shown[0].since_ms, Some(ended));
    // Notices are sent again at every start, so an ended run stays out of them.
    let mut notices = crate::boss_attention::BossAttention::default();
    f.owner.store.add_questions(&mut notices).unwrap();
    assert_eq!(notices.items, vec![]);

    // Starting again replaces the item while the new run works; its cancel opens none.
    let second = start_unbound(&f, &project, &story, "second");
    assert_eq!(items(), vec![]);
    let running = f.owner.store.neutral_execution(&second).unwrap();
    f.owner
        .neutral_command(
            &second,
            "cancel",
            running.sequence,
            super::neutral_execution::NeutralExecutionCommand::Cancel,
        )
        .unwrap();
    assert_eq!(items(), vec![]);

    let third = settled(&f.owner, &start(&f.state, &project, &story, "third")).await;
    assert_eq!(items().len(), 1);
    let dismiss = |caller| {
        neutral_action(
            &f.state,
            &project,
            NeutralAction::DismissEndedRun {
                run_id: third.run.id.clone(),
            },
            caller,
        )
    };
    assert!(dismiss(None).is_err());
    assert_eq!(items().len(), 1);
    // Catches: an item that nobody can close after its checkout was removed.
    let removed = path.with_extension("removed");
    std::fs::rename(&path, &removed).unwrap();
    let foreign = neutral_action(
        &f.state,
        removed.with_extension("other").to_str().unwrap(),
        NeutralAction::DismissEndedRun {
            run_id: third.run.id.clone(),
        },
        Some(NativeCaller::Owner),
    );
    assert!(foreign.is_err());
    assert!(dismiss(None).is_err());
    assert_eq!(items().len(), 1);
    dismiss(Some(NativeCaller::Owner)).unwrap();
    assert_eq!(items(), vec![]);
    std::fs::rename(&removed, &path).unwrap();

    settled(&f.owner, &start(&f.state, &project, &story, "fourth")).await;
    assert_eq!(items().len(), 1);
    let stories = StoryStore::open().unwrap();
    for command in [
        StoryCommand::StartManual,
        StoryCommand::CheckCriterion(0),
        StoryCommand::SubmitReview,
        StoryCommand::Approve,
    ] {
        let revision = stories.get_story(&story).unwrap().revision;
        stories
            .transition_from_local_api(&story, revision, command)
            .unwrap();
    }
    assert_eq!(stories.get_story(&story).unwrap().status, StoryStatus::Done);
    assert_eq!(items(), vec![]);
}

/// Drive one owner by hand until `stop` holds, as the actor would.
#[cfg(unix)]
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

#[path = "delivery_regression_tests.rs"]
mod delivery_regression_tests;
#[path = "delivery_workspace_tests.rs"]
mod delivery_workspace_tests;

// Catches concurrent configured starts republishing the workflow or losing
// the shared workspace hold. Implicit verification refusal is covered by
// delivery_gates_review_complete_candidate_and_skip_failed_verification.
#[test]
fn concurrent_configured_deliveries_share_publication_and_workspace_hold() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let story_ids = [story(&project), story(&project), story(&project)];
    let workflows = WorkflowStore::open().unwrap();
    let log = f.dir.path().join("configured-concurrent-calls");
    install_with(&f, &project, &commands(&log, true));
    assert_eq!(workflows.list_neutral_drafts(&project).unwrap().len(), 1);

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
                        publish: None,
                        pull_request: None,
                        target_branch: None,
                        verify_command: None,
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

// Catches: generic Start claiming a new delivery key, or the reservation
// check preventing an exact retry of an already recorded request.
#[test]
fn generic_start_cannot_create_a_delivery_key_but_can_replay_a_receipt() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let log = f.dir.path().join("configured-generic-calls");
    install_with(&f, &project, &commands(&log, true));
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

#[path = "plan_delivery_install_tests.rs"]
mod install_tests;
