//! Pilot sweeps. Each sweep re-runs one scenario for every durable commit point
//! and adapter entry of its fault-free run and checks the shared invariants.
use super::faults::{Fault, Outcome, execute};
use super::rig::Rig;
use super::scenarios::*;

fn dispatches(golden: &Outcome) -> usize {
    golden
        .events
        .iter()
        .filter(|e| e["kind"]["decision"]["decision"]["type"] == "dispatch")
        .count()
}

#[derive(Clone, Copy)]
enum Group {
    Restart,
    Cancel,
    Duplicate,
    LateCallback,
    LostReply,
}

/// Which durable commit points a sweep visits. The full sweep (every point) is the
/// `full_` test, explicit only. The default keeps the three boundaries a fault changes
/// behaviour at: the first commit (admission and claim), the middle of the graph, and
/// the last non-terminal commit (settle); plus every known stall. A fault between two
/// ordinary mid-graph commits repeats one of these three shapes.
fn crash_points(commits: usize, full: bool) -> Vec<usize> {
    if full {
        return (1..commits).collect();
    }
    let mut points = vec![1, commits / 2, commits.saturating_sub(1)];
    points.retain(|k| (1..commits).contains(k));
    points.sort_unstable();
    points.dedup();
    points
}

/// Returns the number of permutations executed.
async fn sweep(scenario: Scenario, groups: &[Group], full: bool) -> usize {
    let golden = execute(&scenario, Fault::None, None).await;
    let commits = golden.events.len();
    let entries = dispatches(&golden);
    let mut runs = 1;
    let mut unbound = 0;
    let mut second_wake = 0;
    // Crash points: the last commit is terminal, so a fault there is a no-op.
    for k in crash_points(commits, full) {
        for group in groups {
            let fault = match group {
                Group::Restart => Fault::Restart(k),
                Group::Cancel => Fault::Cancel(k),
                Group::Duplicate => Fault::Duplicate(k),
                Group::LateCallback => Fault::LateCallback(k),
                Group::LostReply => continue,
            };
            let outcome = execute(&scenario, fault, Some(&golden)).await;
            assert!(
                outcome.reached,
                "{}: {fault:?} never reached its commit point",
                scenario.name
            );
            unbound += usize::from(outcome.unbound_after_restart);
            second_wake += usize::from(outcome.needed_second_wake);
            runs += 1;
        }
    }
    if groups.iter().any(|g| matches!(g, Group::LostReply)) {
        for n in 1..=entries {
            for fault in [Fault::LostReply(n), Fault::LostReplyRestart(n)] {
                let outcome = execute(&scenario, fault, Some(&golden)).await;
                unbound += usize::from(outcome.unbound_after_restart);
                second_wake += usize::from(outcome.needed_second_wake);
                runs += 1;
            }
        }
    }
    eprintln!(
        "SWEEP {}: {commits} commits, {entries} adapter entries, {runs} runs, {unbound} left unbound by restart, {second_wake} needed a second wake",
        scenario.name
    );
    runs
}

/// One test per fault family and scenario, so each is a short case of its own.
macro_rules! sweep_tests {
    ($scenario:ident, $($name:ident: $group:expr,)* ; full $full:ident) => {
        $(
            #[tokio::test]
            async fn $name() {
                assert!(sweep($scenario(), &[$group], false).await > 1);
            }
        )*

        /// Every commit point and every fault, explicit only
        /// (`cargo nextest run --run-ignored only -E 'test(/::full_sweep_/)'`): about
        /// 65 runs, 67-81 s on the CI Linux runner. No master validation or release CI runs it.
        #[tokio::test]
        #[ignore = "full commit-point sweep, run explicitly"]
        async fn $full() {
            let all = [Group::Restart, Group::Cancel, Group::Duplicate, Group::LateCallback, Group::LostReply];
            assert!(sweep($scenario(), &all, true).await > 10);
        }
    };
}

// Catches: a restart, cancel, lost reply or duplicate callback at the first, middle and
// last durable point of scheduled text -> model -> condition -> exact approval writes
// twice, advances the graph without output, releases a claim early, or reconciles to
// another result.
sweep_tests!(a_scheduled_text,
    sweep_a_restart: Group::Restart,
    sweep_a_cancel: Group::Cancel,
    sweep_a_duplicate: Group::Duplicate,
    sweep_a_late_callback: Group::LateCallback,
    sweep_a_lost_reply: Group::LostReply,
    ; full full_sweep_a_scheduled_text_model_condition_approval);

// Catches: the same faults around script -> native artifact pin -> pinned subflow.
sweep_tests!(b_script_native_subflow,
    sweep_b_restart: Group::Restart,
    sweep_b_cancel: Group::Cancel,
    sweep_b_duplicate: Group::Duplicate,
    sweep_b_late_callback: Group::LateCallback,
    sweep_b_lost_reply: Group::LostReply,
    ; full full_sweep_b_script_native_pinned_subflow);

// Catches: recovery repeatedly cancels an already settled effect, so the actor
// never drains and the replacement owner cannot open the run database.
#[tokio::test]
async fn restart_releases_run_database_after_effects_settle() {
    let scenario = a_scheduled_text();
    let mut rig = (scenario.build)();
    let id = (rig.start)(&rig);
    let run = rig.settle(&id, std::time::Duration::from_secs(2)).await;
    (scenario.expect)(&rig, &run);

    // Drain a recovery pass over the terminal ledger before giving up its owner
    // reference, even if the restart drops the rig's reference first.
    let owner = rig.owner.clone();
    let drain = tokio::spawn(async move {
        super::runtime::run_actor(
            std::sync::Arc::downgrade(&owner),
            id,
            std::sync::Arc::new(tokio::sync::Notify::new()),
        )
        .await;
        drop(owner);
    });
    rig.restart().await;
    drain.await.unwrap();
}

// Catches: a scheduled tick after a daemon restart builds its registry before the fresh
// host loads the project catalog, so the first due occurrence fails with "handler
// unavailable: host.approval@1" and is not admitted.
#[tokio::test]
async fn first_tick_after_restart_admits_the_due_occurrence() {
    let mut rig = (a_scheduled_text().build)();
    rig.restart().await;
    let admitted = crate::workflows::scheduled_trigger::tick(&rig.state, chrono::Utc::now());
    // tick() logs a failing binding instead of returning Err, so assert the admission.
    assert_eq!(admitted.map(|a| a.len()), Ok(1));
}

// Catches: a scheduled run created before a daemon restart is never rebound to its
// trusted caller by the repeated tick, so the actor admits nothing and the run stays
// Running until its deadline.
#[tokio::test]
async fn repeated_tick_after_restart_rebinds_the_existing_run() {
    let mut rig = (a_scheduled_text().build)();
    let id = (rig.start)(&rig);
    rig.restart().await;
    let now = chrono::Utc::now();
    let _ = crate::workflows::scheduled_trigger::tick(&rig.state, now);
    let _ = crate::workflows::scheduled_trigger::tick(&rig.state, now);
    assert!(
        rig.bound(&id),
        "run {id} is still unbound after the repeated tick"
    );
}

/// A trigger resource that still names a run whose rows cannot be read. It sorts
/// before every real run id, so a rebind pass meets it first.
fn hold_resource_with_unreadable_run(rig: &Rig) {
    rig.owner
        .store
        .trigger_connection()
        .unwrap()
        .execute(
            "INSERT INTO neutral_trigger_resources(project,binding_id,resource,active_run) \
             VALUES(?1,'ghost-binding','ghost-resource','000-unreadable-run')",
            [&rig.project],
        )
        .unwrap();
}

// Catches: one old run whose rebind fails aborts the whole admission pass of its
// project, so a different due occurrence is never admitted (starved every tick).
#[tokio::test]
async fn an_unreadable_old_run_does_not_starve_the_due_occurrence() {
    let mut rig = (a_scheduled_text().build)();
    hold_resource_with_unreadable_run(&rig);
    rig.restart().await;
    let admitted = crate::workflows::scheduled_trigger::tick(&rig.state, chrono::Utc::now());
    assert_eq!(admitted.map(|a| a.len()), Ok(1));
}

// Catches: the failed rebind of one old run stops the pass (early return instead of
// moving on), so a later genuinely unbound run stays unbound after the restart.
#[tokio::test]
async fn an_unreadable_old_run_does_not_block_the_rebind_of_another_run() {
    let mut rig = (a_scheduled_text().build)();
    let id = (rig.start)(&rig);
    hold_resource_with_unreadable_run(&rig);
    rig.restart().await;
    let now = chrono::Utc::now();
    let _ = crate::workflows::scheduled_trigger::tick(&rig.state, now);
    let _ = crate::workflows::scheduled_trigger::tick(&rig.state, now);
    assert!(
        rig.bound(&id),
        "run {id} is still unbound behind the unreadable run"
    );
}

// Catches: the pending intent of a real scheduled binding whose active run cannot be read
// makes flush_trigger_intents return Err for the whole project, so a later due binding
// (sorts after it) is reserved but never started on any tick. The adjacent tests above
// hold a ghost binding with no pending intent and never reach that read.
#[tokio::test]
async fn an_unreadable_active_run_with_a_pending_intent_does_not_starve_a_later_binding() {
    use crate::workflows::{
        WorkflowStore, neutral_host::NeutralCatalogHost, run::neutral_runtime::NeutralHost,
    };
    let rig = (a_scheduled_text().build)();
    let store = WorkflowStore::open().unwrap();
    let first = store.all_neutral_trigger_bindings().unwrap().remove(0);
    let catalog = rig.host.catalog(&rig.project).unwrap();
    let handlers = rig.host.registry().available_handlers();
    let mut draft = first.draft.clone();
    draft.id = "weekly-text".into();
    draft.resource_prefix = "schedule:weekly-text".into();
    let second = store
        .save_neutral_trigger_binding(&rig.project, 0, draft, &catalog, &handlers)
        .unwrap();
    store
        .enable_neutral_trigger_binding(
            &rig.project,
            "weekly-text",
            second.revision,
            true,
            &Default::default(),
            &catalog,
            &handlers,
        )
        .unwrap();
    // The first binding's resource names a run that cannot be read; its due
    // occurrence becomes a pending intent behind that run.
    rig.owner
        .store
        .trigger_connection()
        .unwrap()
        .execute(
            "INSERT INTO neutral_trigger_resources(project,binding_id,resource,active_run) \
             VALUES(?1,'daily-text','schedule:daily-text','000-unreadable-run')",
            [&rig.project],
        )
        .unwrap();
    let admitted = crate::workflows::scheduled_trigger::tick(&rig.state, chrono::Utc::now())
        .unwrap_or_default();
    let weekly = admitted.iter().find(|a| a.binding_id == "weekly-text");
    assert!(
        weekly.is_some_and(|a| a.run_id.is_some()),
        "later binding was not started behind the unreadable run: {admitted:?}"
    );
    assert!(
        admitted
            .iter()
            .any(|a| a.binding_id == "daily-text" && a.run_id.is_none()),
        "the intent behind the unreadable run must stay pending: {admitted:?}"
    );
}

// Catches: a host restart between the dispatch commit and the result commit of a script
// activity leaves the run waiting with no question and no way on. The operator question
// (answered by the scripted operator of `settle`) is the documented way on.
#[tokio::test]
async fn b_restart_between_script_dispatch_and_observe_completes() {
    let scenario = b_script_native_subflow();
    let outcome = super::faults::execute(&scenario, Fault::Restart(5), None).await;
    assert!(
        matches!(
            outcome.run.status,
            super::run::neutral_execution::NeutralStatus::Completed { .. }
        ),
        "{:?}",
        outcome.run.status
    );
}

// Catches: after a restart that lost a script reply, the script runs again without an
// operator decision (a mutating one writes twice), or a read-only one stalls silently.
// The "adapter twice" invariant cannot see this, so the script counts its own executions.
// Mutating: one run, uncertainty kept. Read-only: one run and an operator question;
// "run again" runs it exactly once more and completes; "abandon" fails the activity.
#[tokio::test]
async fn restart_after_a_lost_script_reply_asks_the_operator_before_any_rerun() {
    use super::run::neutral_effects::EffectOutcome;
    use super::run::neutral_execution::NeutralStatus;
    let patience = std::time::Duration::from_millis(2500);
    let runs = |rig: &super::rig::Rig| {
        std::fs::read_to_string(std::path::Path::new(&rig.project).join("script-runs.log"))
            .unwrap()
            .lines()
            .count()
    };
    for (mutation, decision) in [
        (true, None),
        (false, None),
        (false, Some(true)),
        (false, Some(false)),
    ] {
        let label = format!("mutation={mutation} answer={decision:?}");
        let mut rig = build_script_marker(mutation);
        rig.calls
            .lose
            .store(1, std::sync::atomic::Ordering::Release);
        let id = (rig.start)(&rig);
        rig.settle_unanswered(&id, patience).await;
        rig.restart().await;
        assert_eq!((rig.start)(&rig), id);
        rig.wake(&id);
        let run = rig.settle_unanswered(&id, patience).await;
        assert!(rig.bound(&id), "{label}: run unbound after resume");
        assert_eq!(runs(&rig), 1, "{label}: rerun without a decision: {run:?}");
        assert_eq!(run.status, NeutralStatus::Running, "{label}: {run:?}");
        let open = run
            .effects
            .values()
            .any(|e| e.question.is_some() && e.answer.is_none());
        assert_eq!(open, !mutation, "{label}: operator question: {run:?}");
        if mutation {
            // Reconcile ran after the restart and kept the manual uncertainty.
            assert!(
                run.effects.values().any(|e| matches!(
                    e.observation.as_ref().map(|o| &o.outcome),
                    Some(EffectOutcome::Uncertain { diagnostic }) if diagnostic.contains("retry is never automatic")
                )),
                "{label}: {run:?}"
            );
            continue;
        }
        let Some(approved) = decision else { continue };
        rig.answer_open(&id, approved);
        let run = rig.settle_unanswered(&id, patience).await;
        if approved {
            assert_eq!(runs(&rig), 2, "{label}: {run:?}");
            assert!(
                matches!(run.status, NeutralStatus::Completed { .. }),
                "{label}: {:?}",
                run.status
            );
        } else {
            assert_eq!(runs(&rig), 1, "{label}: {run:?}");
            assert!(
                matches!(&run.status, NeutralStatus::Failed { diagnostic } if diagnostic.contains("abandoned")),
                "{label}: {:?}",
                run.status
            );
        }
    }
}

// Catches: the question about a lost script reply could not be saved once, and the
// run then waits until its deadline without a question.
#[tokio::test]
async fn a_lost_script_reply_asks_after_a_transient_write_failure() {
    let open = |run: &super::run::neutral_execution::NeutralExecution| {
        run.effects
            .values()
            .any(|e| e.question.is_some() && e.answer.is_none())
    };
    let patience = std::time::Duration::from_millis(2500);
    let mut rig = build_script_marker(false);
    rig.calls
        .lose
        .store(1, std::sync::atomic::Ordering::Release);
    // Before the start: the owner asks as soon as the lost reply is reconciled.
    rig.owner
        .store
        .connect()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_question BEFORE INSERT ON neutral_workflow_events
             WHEN NEW.command_id LIKE 'daemon:script-rerun-question:%'
             BEGIN SELECT RAISE(FAIL, 'injected write failure'); END;",
        )
        .unwrap();
    let id = (rig.start)(&rig);
    rig.settle_unanswered(&id, patience).await;
    rig.restart().await;
    assert_eq!((rig.start)(&rig), id);
    rig.wake(&id);
    let run = rig.settle_unanswered(&id, patience).await;
    assert!(!open(&run), "the injected failure had no effect: {run:?}");
    rig.owner
        .store
        .connect()
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_question;")
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while !open(&rig.owner.store.neutral_execution(&id).unwrap()) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the actor must ask again without a wake");
}

// Catches: the model slots of a fork end uncertain and the run waits silently until its
// deadline with nothing surfaced (run ffacdc58 on sstraus/tuicommander#166), or a slot
// runs again without an operator decision. Each slot asks run again / abandon, naming
// the activity and the diagnostic; run again dispatches that slot exactly once more;
// abandon ends the run before its deadline.
#[tokio::test]
async fn uncertain_model_slots_of_a_fork_each_ask_the_operator() {
    use super::run::neutral_effects::EffectOutcome;
    use super::run::neutral_execution::NeutralStatus;
    let patience = std::time::Duration::from_millis(2500);
    let open = |run: &super::run::neutral_execution::NeutralExecution| {
        run.effects
            .values()
            .filter(|e| e.question.is_some() && e.answer.is_none())
            .cloned()
            .collect::<Vec<_>>()
    };
    let rig = build_model_fork();
    let started = std::time::Instant::now();
    let id = (rig.start)(&rig);
    let run = rig.settle_unanswered(&id, patience).await;
    assert_eq!(run.status, NeutralStatus::Running, "{run:?}");
    assert_eq!(
        rig.calls.entries.lock().len(),
        2,
        "rerun without a decision"
    );
    let questions = open(&run);
    assert_eq!(
        questions.len(),
        2,
        "one question per uncertain slot: {run:?}"
    );
    for effect in &questions {
        let title = &effect.question.as_ref().unwrap().title;
        let Some(EffectOutcome::Uncertain { diagnostic }) =
            effect.observation.as_ref().map(|o| &o.outcome)
        else {
            panic!("question on a slot that is not uncertain: {effect:?}");
        };
        assert!(
            title.contains("model.request")
                && title.contains(diagnostic.as_str())
                && diagnostic.contains("model unavailable"),
            "question must name the activity and the original diagnostic: {title:?} / {diagnostic:?}"
        );
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "questions surfaced only after {:?}",
        started.elapsed()
    );
    // The operator sees these questions only through the run list and the run
    // view. A question on an uncertain observation once passed neither filter,
    // so the run looked busy until it expired (run b1637a5f, 2026-11-28).
    let listed = rig.owner.store.neutral_run_views(&rig.project).unwrap();
    let summary = listed
        .iter()
        .find(|r| r["id"] == id.as_str())
        .unwrap_or_else(|| panic!("run {id} not listed: {listed:?}"));
    assert_eq!(summary["waiting_on_approval"], true, "{summary}");
    let inspected = rig
        .owner
        .store
        .neutral_inspection_view(&id, 0, 500, None, None)
        .unwrap();
    assert_eq!(
        inspected["progress"]["approvals"].as_array().map(Vec::len),
        Some(2),
        "{}",
        inspected["progress"]
    );
    rig.answer_open(&id, true);
    let run = rig.settle_unanswered(&id, patience).await;
    assert_eq!(rig.calls.entries.lock().len(), 3, "run again: {run:?}");
    let retried = run
        .effects
        .values()
        .find(|e| e.reruns == 1)
        .expect("one rerun");
    assert_eq!(
        retried.question.as_ref().map(|q| q.revision),
        Some(2),
        "the rerun ended uncertain again and asks again: {retried:?}"
    );
    assert_eq!(open(&run).len(), 2, "{run:?}");
    let mut run = run;
    while run.status == NeutralStatus::Running && !open(&run).is_empty() {
        rig.answer_open(&id, false);
        run = rig.settle_unanswered(&id, patience).await;
    }
    assert_ne!(
        run.status,
        NeutralStatus::Running,
        "abandon left the run: {run:?}"
    );
    assert_eq!(
        rig.calls.entries.lock().len(),
        3,
        "abandon dispatched: {run:?}"
    );
}

/// Wait for the prerequisite itself, not an idle interval before the runtime
/// has dispatched an effect. The bound does not delay a ready snapshot.
#[cfg(unix)]
async fn wait_for_script_state(
    rig: &Rig,
    id: &str,
    ready: impl Fn(&super::run::neutral_execution::NeutralExecution) -> bool,
) -> super::run::neutral_execution::NeutralExecution {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let changed = rig.owner.neutral_effect_updates.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let run = rig.owner.store.neutral_execution(id).unwrap();
        if ready(&run) {
            return run;
        }
        if tokio::time::timeout_at(deadline, changed).await.is_err() {
            let run = rig.owner.store.neutral_execution(id).unwrap();
            assert!(
                ready(&run),
                "script did not reach its required state: {run:?}"
            );
            return run;
        }
    }
}

// Catches: an operator "run again" starts the script while the process group of the
// original attempt still runs (it survived a TUIC kill), so two copies run at once; or
// the refusal leaves the run Running with no question and no failure until its deadline.
// The group is planted where the original attempt records it.
#[cfg(unix)]
#[tokio::test]
async fn run_again_is_refused_while_the_original_process_group_survives() {
    use super::run::neutral_execution::NeutralStatus;
    use std::os::unix::process::CommandExt;
    let mut rig = build_script_marker(false);
    rig.calls
        .lose
        .store(1, std::sync::atomic::Ordering::Release);
    let id = (rig.start)(&rig);
    let original = wait_for_script_state(&rig, &id, |run| {
        run.effects
            .values()
            .any(|effect| effect.observation.is_some())
    })
    .await;
    assert_eq!(
        runs_of(&rig),
        1,
        "original script did not finish: {original:?}"
    );
    rig.restart().await;
    assert_eq!((rig.start)(&rig), id);
    rig.wake(&id);
    let run = wait_for_script_state(&rig, &id, |run| {
        run.effects
            .values()
            .any(|effect| effect.question.is_some() && effect.answer.is_none())
    })
    .await;
    let effect = run
        .effects
        .values()
        .find(|e| e.question.is_some() && e.answer.is_none())
        .expect("an operator question");
    let revision = effect.question.as_ref().unwrap().revision;
    let owner = format!("{}:script:{}", effect.key.fence.run, effect.key.digest);
    let name: String = owner
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let record = rig
        .owner
        .store
        .database_path()
        .with_extension("processes")
        .join(name);
    let mut survivor = tuic_ipc::process::background_command("sleep")
        .arg("120")
        .process_group(0)
        .spawn()
        .unwrap();
    let survivor_id = survivor.id();
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, survivor_id.to_string()).unwrap();
    rig.answer_open(&id, true);
    let run = wait_for_script_state(&rig, &id, |run| {
        run.effects.values().any(|effect| {
            effect.answer.is_none()
                && effect
                    .question
                    .as_ref()
                    .is_some_and(|question| question.revision != revision)
        })
    })
    .await;
    survivor.kill().unwrap();
    survivor.wait().unwrap();
    let runs = std::fs::read_to_string(std::path::Path::new(&rig.project).join("script-runs.log"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(runs, 1, "rerun started beside a live original: {run:?}");
    // The refusal goes through the ledger as a new question that names the group and
    // asks the operator again; the run neither fails nor waits without a question.
    let effect = run
        .effects
        .values()
        .find(|e| e.question.is_some() && e.answer.is_none())
        .unwrap_or_else(|| panic!("refused rerun left no operator question: {run:?}"));
    let question = effect.question.as_ref().unwrap();
    assert_eq!(question.revision, 2, "{question:?}");
    assert!(
        question.title.contains("may still be running")
            && question.title.contains(&survivor_id.to_string()),
        "{question:?}"
    );
    assert_eq!(run.status, NeutralStatus::Running);
    rig.answer_open(&id, false);
    let run = wait_for_script_state(&rig, &id, |run| run.status != NeutralStatus::Running).await;
    assert!(
        matches!(&run.status, NeutralStatus::Failed { diagnostic } if diagnostic.contains("abandoned")),
        "{:?}",
        run.status
    );
    assert_eq!(runs_of(&rig), 1);
}

#[cfg(unix)]
fn runs_of(rig: &super::rig::Rig) -> usize {
    std::fs::read_to_string(std::path::Path::new(&rig.project).join("script-runs.log"))
        .unwrap()
        .lines()
        .count()
}

// Catches: a leftover record of an earlier attempt (its group long gone) blocks a
// legitimate rerun, or the record outlives the settled effect and misleads a later one.
#[cfg(unix)]
#[tokio::test]
async fn a_stale_process_record_neither_blocks_a_rerun_nor_outlives_the_effect() {
    use super::run::neutral_execution::NeutralStatus;
    let patience = std::time::Duration::from_millis(2500);
    let mut rig = build_script_marker(false);
    rig.calls
        .lose
        .store(1, std::sync::atomic::Ordering::Release);
    let id = (rig.start)(&rig);
    rig.settle_unanswered(&id, patience).await;
    rig.restart().await;
    assert_eq!((rig.start)(&rig), id);
    rig.wake(&id);
    let run = rig.settle_unanswered(&id, patience).await;
    let effect = run.effects.values().next().unwrap();
    let name: String = format!("{}:script:{}", effect.key.fence.run, effect.key.digest)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let record = rig
        .owner
        .store
        .database_path()
        .with_extension("processes")
        .join(name);
    // A process that ran and was reaped: its group id is gone.
    let mut done = tuic_ipc::process::background_command("true")
        .spawn()
        .unwrap();
    let dead = done.id();
    done.wait().unwrap();
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, dead.to_string()).unwrap();
    rig.answer_open(&id, true);
    let run = rig.settle_unanswered(&id, patience).await;
    assert!(
        matches!(run.status, NeutralStatus::Completed { .. }),
        "{:?}",
        run.status
    );
    assert_eq!(runs_of(&rig), 2);
    assert!(!record.exists(), "the record outlived the settled effect");
}

// Catches: a script child that inherits no instance identity, so `tuic` in the step
// resolves the default instance socket and reads or mutates another TUIC instance.
#[cfg(unix)]
#[tokio::test]
async fn script_step_tuic_reaches_its_own_instance() {
    use super::run::neutral_execution::NeutralStatus;
    let rig = build_script_marker(false);
    let project = std::path::Path::new(&rig.project);
    let socket = project.join("own-instance.sock");
    *rig.state.bound_socket_path.write() = socket.clone();
    let id = (rig.start)(&rig);
    let run = wait_for_script_state(&rig, &id, |run| run.status != NeutralStatus::Running).await;
    assert!(
        matches!(run.status, NeutralStatus::Completed { .. }),
        "{run:?}"
    );
    assert_eq!(runs_of(&rig), 1);
    assert_eq!(
        std::fs::read_to_string(project.join("script-socket")).unwrap(),
        socket.to_str().unwrap()
    );
}
