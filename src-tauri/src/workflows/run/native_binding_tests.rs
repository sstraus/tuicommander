//! Host provenance survives restart without replacing caller authority.
use super::native_host::NativeHost;
use super::native_test_support::Fixture;
use super::neutral_runtime::NeutralHost;
use super::{NativeCaller, NativeContext};
use crate::agent_capabilities::CapabilitySet;
use crate::workflows::neutral_host::NeutralCatalogHost;
use serde_json::json;

// Catches restart parking, an Owner retry stealing an Agent run, and a revoked
// Agent being silently promoted to Owner by the background rebind.
#[test]
fn native_binding_restart_preserves_authority_and_revocation() {
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let mut f = Fixture::new();
    f.context = NativeContext::capture(
        &f.state,
        NativeCaller::Owner,
        f.context.workspace_path(),
        vec!["exact-tree".into()],
    )
    .unwrap();
    let run = f.start("verification.run", json!({"check":"exact-tree","commit":f.context.workspace.as_ref().unwrap().baseline_commit,"tree":f.context.workspace.as_ref().unwrap().baseline_tree}));
    let restored = NativeHost::install(&f.state).unwrap();
    assert!(!restored.bound(&run.run.id));
    restored.rebind(&f.owner.store, &run.run.id).unwrap();
    assert!(restored.bound(&run.run.id));
    assert!(
        restored
            .resume_run(
                &f.owner.store,
                &run.run.id,
                Some(&NativeCaller::Owner),
                &run.publication.project
            )
            .unwrap()
    );

    let agent = NativeContext::capture(
        &f.state,
        NativeCaller::Agent("trusted".into()),
        f.context.workspace_path(),
        vec![],
    )
    .unwrap();
    let other = f.start("verification.run", json!({"check":"exact-tree","commit":f.context.workspace.as_ref().unwrap().baseline_commit,"tree":f.context.workspace.as_ref().unwrap().baseline_tree}));
    // Use a fresh host: the original durable Owner record must reject replacement.
    assert!(
        restored
            .bind_run(&f.owner.store, &other.run.id, agent.clone())
            .is_err()
    );
    let (_protocol, runtime) = super::neutral_model_adapter_tests::fixture("{}", false);
    let agent_run = super::native_agent_test_support::role_run_with(
        &f,
        "implementer",
        &runtime,
        NativeCaller::Agent("trusted".into()),
        None,
    );
    let restarted = NativeHost::install(&f.state).unwrap();
    f.state.agent_capabilities.remove("trusted");
    assert!(restarted.rebind(&f.owner.store, &agent_run.run.id).is_err());
    assert!(!restarted.bound(&agent_run.run.id));
    f.state
        .agent_capabilities
        .insert("trusted".into(), CapabilitySet::default());
    restarted.rebind(&f.owner.store, &agent_run.run.id).unwrap();
    assert!(
        restarted
            .resume_run(
                &f.owner.store,
                &agent_run.run.id,
                Some(&NativeCaller::Owner),
                &agent_run.publication.project
            )
            .is_err()
    );
    assert!(
        restarted
            .resume_run(
                &f.owner.store,
                &agent_run.run.id,
                Some(&NativeCaller::Agent("trusted".into())),
                &agent_run.publication.project
            )
            .unwrap()
    );
}
