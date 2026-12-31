use super::neutral_effects::{
    EffectCommand, EffectObservation, EffectOutcome, EffectPreparation, NeutralEffect,
};
use super::neutral_execution::{NeutralExecutionCommand as Command, NeutralStatus};
use super::neutral_execution_tests::{fixture, fixture_with_limits};
use super::neutral_runtime::{NeutralHost, NeutralInvocation, ObservationFuture};
use super::neutral_runtime_tests::Host;
use super::runtime::RuntimeOwner;
use crate::workflows::catalog::content_digest;
use crate::workflows::neutral_admission::{HostContext, HostRegistry};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::Notify;

struct HostFixture {
    inner: Arc<Host>,
    bound: bool,
    calls: AtomicUsize,
    cancels: AtomicUsize,
    dropped: Arc<AtomicUsize>,
}
struct DropEvidence(Arc<AtomicUsize>);
impl Drop for DropEvidence {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
impl NeutralHost for HostFixture {
    fn context(&self, invocation: &NeutralInvocation) -> Result<Box<dyn HostContext>, String> {
        self.inner.context(invocation)
    }
    fn registry(&self) -> HostRegistry<'_> {
        self.inner.registry()
    }
    fn prepare(&self, invocation: &NeutralInvocation) -> Result<EffectPreparation, String> {
        self.inner.prepare(invocation)
    }
    fn bound(&self, _: &str) -> bool {
        self.bound
    }
    fn invoke_effect(&self, _: NeutralEffect) -> ObservationFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let evidence = DropEvidence(self.dropped.clone());
        Box::pin(async move {
            let _evidence = evidence;
            std::future::pending().await
        })
    }
    fn cancel(&self, _: NeutralEffect) -> ObservationFuture {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(EffectObservation {
                stopped: true,
                outcome: EffectOutcome::Uncertain {
                    diagnostic: "fixture stopped".into(),
                },
            })
        })
    }
}

// Catches: unbound/error turns losing their deadline wake, a hung observer
// surviving expiry/cancel, or a stale sequence preventing emergency cancel.
#[tokio::test]
async fn workflow_kernel_deadlines_survive_unbound_errors_and_hung_adapters() {
    for mode in ["unbound", "error", "hung"] {
        let (_dir, owner, run, _) = fixture_with_limits(
            super::neutral::NeutralLimits {
                max_duration_ms: 2_000,
                max_activations: 30,
                max_concurrency: 1,
                effect_quotas: Default::default(),
            },
            false,
            |_, _, _| {},
        );
        let host = Arc::new(HostFixture {
            inner: Host::new(false, false),
            bound: mode != "unbound",
            calls: AtomicUsize::new(0),
            cancels: AtomicUsize::new(0),
            dropped: Arc::new(AtomicUsize::new(0)),
        });
        owner.neutral_host(host.clone());
        if mode == "error" {
            // Fail the real drive transaction before the deadline, then permit
            // expiry. No external notification clears the fault.
            owner
                .store
                .connect()
                .unwrap()
                .execute_batch(&format!(
                    "CREATE TRIGGER injected_drive_failure BEFORE INSERT ON neutral_workflow_events
                 WHEN json_extract(NEW.event_json, '$.at_ms') < {}
                 BEGIN SELECT RAISE(FAIL, 'injected drive failure'); END;",
                    run.deadline_ms,
                ))
                .unwrap();
            assert!(
                owner
                    .drive_neutral_turn(&run.run.id)
                    .unwrap_err()
                    .contains("injected drive failure")
            );
        }
        let notify = Arc::new(Notify::new());
        tokio::time::timeout(
            Duration::from_secs(15),
            super::runtime::run_actor(Arc::downgrade(&owner), run.run.id.clone(), notify.clone()),
        )
        .await
        .expect("actor must expire without any external wake");
        assert_eq!(
            owner.store.neutral_execution(&run.run.id).unwrap().status,
            NeutralStatus::Expired
        );
        if mode == "hung" {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !owner.neutral_effect_calls.lock().is_empty() {
                    notify.notified().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(host.calls.load(Ordering::SeqCst), 1);
            assert_eq!(host.cancels.load(Ordering::SeqCst), 1);
            assert_eq!(host.dropped.load(Ordering::SeqCst), 1);
            assert!(owner.neutral_effect_tasks.lock().is_empty());
        } else {
            assert_eq!(host.calls.load(Ordering::SeqCst), 0);
        }
    }
    let (_dir, owner, run, at) = super::neutral_scope_tests::fixture("loop", 2);
    let (progressed, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    assert!(progressed.sequence > run.sequence);
    let cancelled = owner
        .neutral_command_at(
            &run.run.id,
            "stale-cancel",
            run.sequence,
            Command::Cancel,
            at,
        )
        .unwrap();
    assert_eq!(cancelled.status, NeutralStatus::Cancelled);
    assert_eq!(
        owner
            .neutral_command_at(&run.run.id, "stale-cancel", 0, Command::Cancel, at + 1)
            .unwrap(),
        cancelled
    );
    assert!(
        owner
            .neutral_command_at(&run.run.id, "stale-cancel", 0, Command::Step, at)
            .unwrap_err()
            .contains("reused")
    );

    // Cancel a live adapter before its deadline, not just at timeout.
    let (_dir, owner, run, _) = fixture(30, false);
    let host = Arc::new(HostFixture {
        inner: Host::new(false, false),
        bound: true,
        calls: AtomicUsize::new(0),
        cancels: AtomicUsize::new(0),
        dropped: Arc::new(AtomicUsize::new(0)),
    });
    owner.neutral_host(host.clone());
    let (prepared, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    let notify = Arc::new(Notify::new());
    owner.dispatch_neutral(&prepared, &notify).unwrap();
    owner
        .neutral_command(&run.run.id, "cancel-live", 0, Command::Cancel)
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        super::runtime::run_actor(Arc::downgrade(&owner), run.run.id.clone(), notify.clone()),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !owner.neutral_effect_calls.lock().is_empty() {
            notify.notified().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(host.dropped.load(Ordering::SeqCst), 1);
    assert_eq!(host.cancels.load(Ordering::SeqCst), 1);
}

/// The ledger refuses every event whose command id matches, until `accept_again`.
fn refuse(owner: &RuntimeOwner, command_id: &str) {
    refuse_when(owner, &format!("NEW.command_id LIKE '{command_id}'"));
}

fn refuse_when(owner: &RuntimeOwner, condition: &str) {
    owner
        .store
        .connect()
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER injected_refusal BEFORE INSERT ON neutral_workflow_events
             WHEN {condition}
             BEGIN SELECT RAISE(FAIL, 'injected write failure'); END;"
        ))
        .unwrap();
}

fn accept_again(owner: &RuntimeOwner) {
    owner
        .store
        .connect()
        .unwrap()
        .execute_batch("DROP TRIGGER injected_refusal;")
        .unwrap();
}

/// Reads the run until `ready` accepts it. Never wakes the actor.
async fn read_until(
    owner: &RuntimeOwner,
    run: &str,
    ready: impl Fn(&super::neutral_execution::NeutralExecution) -> bool,
) -> super::neutral_execution::NeutralExecution {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = owner.store.neutral_execution(run).unwrap();
            if ready(&snapshot) {
                return snapshot;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the run never reached the expected state")
}

// Catches: a start of a step that could not be saved is only logged, and the run
// sleeps until its deadline.
#[tokio::test]
async fn a_step_starts_after_a_transient_write_failure_without_a_wake() {
    let (_dir, owner, run, _) = fixture(30, false);
    let host = Host::new(false, false);
    owner.neutral_host(host.clone());
    refuse(&owner, "effect-dispatch:%");
    let actor = tokio::spawn(super::runtime::run_actor(
        Arc::downgrade(&owner),
        run.run.id.clone(),
        Arc::new(Notify::new()),
    ));
    // The claim follows the saved preparation in the same turn.
    read_until(&owner, &run.run.id, |run| !run.effects.is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);
    accept_again(&owner);
    tokio::time::timeout(Duration::from_secs(20), actor)
        .await
        .expect("the actor must try the start again by itself")
        .unwrap();
    assert_eq!(
        owner.store.neutral_execution(&run.run.id).unwrap().status,
        NeutralStatus::Completed {
            outcome: "done".into()
        }
    );
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
}

// Catches: the actor of an ended run stops after a cancel that could not be saved,
// so the running step is never told to stop.
#[tokio::test]
async fn an_ended_run_stops_its_step_after_a_transient_write_failure() {
    let (_dir, owner, run, _) = fixture(30, false);
    let host = Arc::new(HostFixture {
        inner: Host::new(false, false),
        bound: true,
        calls: AtomicUsize::new(0),
        cancels: AtomicUsize::new(0),
        dropped: Arc::new(AtomicUsize::new(0)),
    });
    owner.neutral_host(host.clone());
    let (prepared, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    let notify = Arc::new(Notify::new());
    owner.dispatch_neutral(&prepared, &notify).unwrap();
    owner
        .neutral_command(&run.run.id, "cancel-live", 0, Command::Cancel)
        .unwrap();
    refuse(&owner, "effect:%");
    let actor = tokio::spawn(super::runtime::run_actor(
        Arc::downgrade(&owner),
        run.run.id.clone(),
        notify,
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host.cancels.load(Ordering::SeqCst), 0);
    accept_again(&owner);
    tokio::time::timeout(Duration::from_secs(20), actor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(host.cancels.load(Ordering::SeqCst), 1);
    let stopped = read_until(&owner, &run.run.id, |run| {
        run.effects
            .values()
            .all(|effect| effect.observation.is_some())
    })
    .await;
    assert_eq!(stopped.status, NeutralStatus::Cancelled);
}

// Catches: the result of a finished step is dropped because it could not be saved at
// once, and the run sleeps until its deadline or loses the result.
#[tokio::test]
async fn a_step_result_survives_a_transient_write_failure_without_a_wake() {
    let (_dir, owner, run, _) = fixture(30, false);
    let host = Host::new(false, false);
    owner.neutral_host(host.clone());
    let (prepared, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    let notify = Arc::new(Notify::new());
    owner.dispatch_neutral(&prepared, &notify).unwrap();
    // The observer runs at the next await of this single-threaded test.
    refuse(&owner, "effect:%");
    let actor = tokio::spawn(super::runtime::run_actor(
        Arc::downgrade(&owner),
        run.run.id.clone(),
        notify,
    ));
    // Longer than the six short retries: a long outage keeps the real result too.
    tokio::time::sleep(Duration::from_secs(7)).await;
    let waiting = owner.store.neutral_execution(&run.run.id).unwrap();
    assert!(waiting.effects.values().all(|e| e.observation.is_none()));
    accept_again(&owner);
    tokio::time::timeout(Duration::from_secs(20), actor)
        .await
        .expect("the actor must continue after the result is saved")
        .unwrap();
    let finished = owner.store.neutral_execution(&run.run.id).unwrap();
    assert_eq!(
        finished.status,
        NeutralStatus::Completed {
            outcome: "done".into()
        }
    );
    assert_eq!(finished.outputs.unwrap().values["result"], 7);
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
}

// Catches: a result that the rules of the run refuse is tried again instead of
// becoming a visible uncertainty at once.
#[tokio::test]
async fn a_refused_step_result_becomes_uncertain_at_once() {
    let (_dir, owner, run, _) = fixture(30, false);
    owner.neutral_host(Host::new(false, true));
    let (prepared, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    let notify = Arc::new(Notify::new());
    owner.dispatch_neutral(&prepared, &notify).unwrap();
    tokio::time::timeout(Duration::from_secs(10), notify.notified())
        .await
        .unwrap();
    let run = owner.store.neutral_execution(&run.run.id).unwrap();
    let effect = run.effects.values().next().unwrap();
    assert!(
        matches!(
            effect.observation.as_ref().map(|o| &o.outcome),
            Some(EffectOutcome::Uncertain { diagnostic }) if diagnostic.contains("undeclared outcome")
        ),
        "{:?}",
        effect.observation
    );
}

/// A finished step whose result the ledger keeps refusing, and the task that saves it.
/// Only the stop request of the step is accepted.
async fn refused_save() -> (
    tempfile::TempDir,
    Arc<RuntimeOwner>,
    String,
    tokio::task::JoinHandle<()>,
) {
    let (dir, owner, run, _) = fixture(30, false);
    owner.neutral_host(Host::new(false, false));
    let (prepared, _) = owner.drive_neutral_turn(&run.run.id).unwrap();
    owner
        .dispatch_neutral(&prepared, &Arc::new(Notify::new()))
        .unwrap();
    let started = owner.store.neutral_execution(&run.run.id).unwrap();
    let key = started.effects.values().next().unwrap().key.clone();
    let stop = content_digest(&EffectCommand::Cancel { key }).unwrap();
    refuse_when(
        &owner,
        &format!("NEW.command_id LIKE 'effect:%' AND NEW.command_id <> 'effect:{stop}'"),
    );
    let save = owner.neutral_effect_observers.lock().remove(0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!save.is_finished(), "a refused save must be tried again");
    (dir, owner, run.run.id, save)
}

// Catches: the task that saves a step result keeps a released owner and its database
// alive, or goes on writing for a cancelled run, for as long as the ledger refuses it.
#[tokio::test]
async fn a_refused_save_ends_with_its_owner_or_its_run() {
    let ended = async |save: tokio::task::JoinHandle<()>| {
        let end = tokio::time::timeout(Duration::from_secs(20), save)
            .await
            .expect("the save goes on after its owner or its run ended");
        assert!(end.is_ok() || end.is_err_and(|error| error.is_cancelled()));
    };

    let (_dir, owner, _, save) = refused_save().await;
    drop(owner);
    ended(save).await;

    let (_dir, owner, run, save) = refused_save().await;
    owner
        .neutral_command(&run, "cancel-live", 0, Command::Cancel)
        .unwrap();
    let actor = tokio::spawn(super::runtime::run_actor(
        Arc::downgrade(&owner),
        run,
        Arc::new(Notify::new()),
    ));
    ended(save).await;
    actor.await.unwrap();
}

async fn answer_a_refused_start(approved: bool) -> NeutralStatus {
    let (_dir, owner, run, _) = fixture(30, false);
    let host = Host::new(false, false);
    owner.neutral_host(host.clone());
    refuse(&owner, "effect-dispatch:%");
    let notify = Arc::new(Notify::new());
    let actor = tokio::spawn(super::runtime::run_actor(
        Arc::downgrade(&owner),
        run.run.id.clone(),
        notify.clone(),
    ));
    let asked = read_until(&owner, &run.run.id, |run| {
        run.effects.values().any(|effect| effect.question.is_some())
    })
    .await;
    // One admission per try: 100 ms doubles to 5 s in six failures, the seventh asks.
    assert_eq!(host.admitted.lock().len(), 7);
    let items = owner.store.attention_items().unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(
        items[0].title,
        "test.increment could not start: save neutral decision: injected write failure. \
         Try again, or abandon the activity?"
    );
    accept_again(&owner);
    let effect = asked.effects.values().next().unwrap();
    owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Answer {
                key: effect.key.clone(),
                revision: effect.question.as_ref().unwrap().revision,
                approved,
            },
        )
        .unwrap();
    notify.notify_one();
    tokio::time::timeout(Duration::from_secs(20), actor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(host.calls.load(Ordering::SeqCst), usize::from(approved));
    owner.store.neutral_execution(&run.run.id).unwrap().status
}

// Catches: a start that is refused for good retries without a limit, or the run
// waits and nothing in Needs you says why.
#[tokio::test]
async fn a_start_that_stays_refused_asks_the_operator() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _config = crate::config::set_config_dir_override(config.path().into());
    let (again, abandoned) =
        tokio::join!(answer_a_refused_start(true), answer_a_refused_start(false));
    assert_eq!(
        again,
        NeutralStatus::Completed {
            outcome: "done".into()
        }
    );
    assert!(
        matches!(&abandoned, NeutralStatus::Failed { diagnostic } if diagnostic.contains("declined")),
        "{abandoned:?}"
    );
}
