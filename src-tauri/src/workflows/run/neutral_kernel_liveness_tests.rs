use super::neutral_effects::{EffectObservation, EffectOutcome, EffectPreparation, NeutralEffect};
use super::neutral_execution::{NeutralExecutionCommand as Command, NeutralStatus};
use super::neutral_execution_tests::{fixture, fixture_with_limits};
use super::neutral_runtime::{NeutralHost, NeutralInvocation, ObservationFuture};
use super::neutral_runtime_tests::Host;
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
