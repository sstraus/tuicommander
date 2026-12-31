use super::super::NativeCaller;
use super::super::native_test_support::{Fixture, publish_native_fixture};
use super::native_public_support::{attach, call, ready, request};
use crate::workflows::WorkflowStore;
use crate::workflows::neutral_api::model::NeutralAction;
use crate::workflows::neutral_host::NeutralCatalogHost;
use serde_json::json;
use tuic_ipc::paths::CanonicalPath as _;

// Catches: verification step always refused with unknown host verification check
// in production, start JSON selecting arbitrary names, or retry losing capture.
#[tokio::test]
async fn native_public_checks_capture_repository_config_and_retry_keeps_capture() {
    use crate::workflows::data_binding::DataSource;
    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let argv = ["git", "diff", "--exit-code"];
    let f = Fixture::with_repository_check(config.path(), &argv);
    attach(&f);
    let pin = f.context.pin_artifact(&["artifact.txt".into()]).unwrap();
    let mut request = request(
        &f,
        "verification.run",
        json!({"check":"injected-check","commit":pin.commit,"tree":pin.tree}),
    );
    assert!(
        call(
            &f,
            NeutralAction::Start {
                request: request.clone()
            },
            Some(NativeCaller::Owner)
        )
        .unwrap_err()
        .contains("published constant")
    );
    assert!(
        f.owner
            .store
            .neutral_start_receipt(
                &request,
                &crate::workflows::catalog::content_digest(&request).unwrap()
            )
            .unwrap()
            .is_none()
    );
    let store = WorkflowStore::open().unwrap();
    let catalog = f.host.catalog(&request.publication.project).unwrap();
    let handlers =
        crate::workflows::run::NeutralHost::registry(f.host.as_ref()).available_handlers();
    let previous = store
        .get_neutral_publication(
            &request.publication.project,
            &request.publication.id,
            1,
            &catalog,
            &handlers,
        )
        .unwrap();
    let mut definition = previous.definition;
    definition.input_bindings.get_mut(&0).unwrap().insert(
        "request".into(),
        DataSource::Object {
            fields: [
                (
                    "check".into(),
                    DataSource::Constant {
                        value: json!("exact-tree"),
                    },
                ),
                (
                    "commit".into(),
                    DataSource::Constant {
                        value: json!(pin.commit),
                    },
                ),
                (
                    "tree".into(),
                    DataSource::Constant {
                        value: json!(pin.tree),
                    },
                ),
            ]
            .into(),
        },
    );
    publish_native_fixture(
        &store,
        f.host.as_ref(),
        &catalog,
        &request.publication.project,
        &request.publication.id,
        1,
        definition,
    )
    .unwrap();
    request.publication.revision = 2;
    let run = call(
        &f,
        NeutralAction::Start {
            request: request.clone(),
        },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    std::fs::remove_file(f.context.workspace_path().join(".tuic/checks.toml")).unwrap();
    call(
        &f,
        NeutralAction::Start { request },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    let run = ready(&f, run);
    let checked = f.dispatch(&run).await;
    let receipt = serde_json::to_value(checked.effects.values().next().unwrap()).unwrap();
    let check = &receipt["observation"]["outcome"]["result"]["outputs"]["receipt"];
    assert_eq!(check["checkId"], "exact-tree", "{receipt}");
    assert_eq!(check["argv"], json!(argv), "{receipt}");
    assert_eq!(check["exitCode"], 0, "{receipt}");
}

// Catches: populated worktree inventory redirects publication ownership to the
// common checkout, so its missing policy refuses the registered task's check.
#[tokio::test]
async fn native_public_worktree_check_policy_keeps_project_identity_after_inventory_refresh() {
    use super::super::check::git_output;
    use super::super::native_operations::NativeContext;
    use crate::workflows::data_binding::DataSource;
    use crate::workflows::neutral_api::{model::NeutralReply, neutral_action};

    let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let argv = ["git", "diff", "--exit-code"];
    let mut f = Fixture::with_repository_check(config.path(), &argv);
    attach(&f);
    let common = f.context.workspace_path().to_path_buf();
    let task = f.dir.path().join("task");
    git_output(
        &common,
        &["worktree", "add", "-b", "task", task.to_str().unwrap()],
    )
    .unwrap();
    // Production keeps the verbatim Windows spelling here (story 3581-da01).
    let task = task.canonicalize_verbatim().unwrap();
    std::fs::rename(common.join(".tuic"), task.join(".tuic")).unwrap();
    let project = task.to_str().unwrap();
    let registry_file = config.path().join("repositories.json");
    let sparse = json!({"repos": {project: {}}});
    std::fs::write(&registry_file, sparse.to_string()).unwrap();
    f.context = NativeContext::capture(
        &f.state,
        NativeCaller::Owner,
        &task,
        vec!["exact-tree".into()],
    )
    .unwrap();
    let pin = f.context.pin_artifact(&["artifact.txt".into()]).unwrap();
    let check_request = json!({"check":"exact-tree","commit":pin.commit,"tree":pin.tree});
    let template = f.start_custom("verification.run", check_request.clone(), |definition| {
        definition.input_bindings.get_mut(&0).unwrap().insert(
            "request".into(),
            DataSource::Constant {
                value: check_request.clone(),
            },
        );
    });
    let action = |action| neutral_action(&f.state, project, action, Some(NativeCaller::Owner));
    let NeutralReply::Draft(draft) = action(NeutralAction::CreateDraft {
        name: "Worktree verification".into(),
        definition: template.publication.definition.clone(),
        editor: Default::default(),
    })
    .unwrap() else {
        panic!("expected draft")
    };
    assert_eq!(draft.project, project);

    let populated = json!({"repos": {project: {"workspaces": {
        "main": {"worktreePath": common, "parentRepoPath": null},
        "task": {"worktreePath": task, "parentRepoPath": common}
    }}}});
    std::fs::write(&registry_file, populated.to_string()).unwrap();
    // This is the journal mapping that must not become workflow identity.
    assert_eq!(
        crate::progress::resolve_owning_project(Some(project)).unwrap(),
        common
    );
    let NeutralReply::Publication(published) = action(NeutralAction::Publish {
        id: draft.id,
        expected_revision: draft.revision,
    })
    .unwrap() else {
        panic!("expected publication")
    };
    assert_eq!(published.publication.project, project);
    let mut request = template.run.request;
    request.publication.id = published.publication.id;
    request.publication.revision = published.publication.revision;
    request.publication.project = published.publication.project;
    request.request_id = "worktree-verification".into();
    // A check run in the common checkout would see this unstaged difference.
    std::fs::write(
        common.join("artifact.txt"),
        "common checkout stays untouched",
    )
    .unwrap();
    assert!(!common.join(".tuic/checks.toml").exists());
    let run = call(
        &f,
        NeutralAction::Start {
            request: request.clone(),
        },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    std::fs::write(&registry_file, sparse.to_string()).unwrap();
    let retry = call(
        &f,
        NeutralAction::Start {
            request: request.clone(),
        },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    assert_eq!(retry.run.id, run.run.id);
    assert_eq!(retry.run.request.publication.project, project);

    let mut injected = request;
    injected.request_id = "foreign-workspace".into();
    injected.subject.as_mut().unwrap().insert(
        "workspace".into(),
        json!({"reference":"workspace","id":common}),
    );
    let injected = call(
        &f,
        NeutralAction::Start { request: injected },
        Some(NativeCaller::Owner),
    )
    .unwrap();
    // Native subject admission runs at dispatch, before any adapter call.
    let injected = ready(&f, injected);
    let refused = f.dispatch(&injected).await;
    assert!(
        matches!(&refused.status,
            super::super::neutral_execution::NeutralStatus::Failed { diagnostic }
                if diagnostic.contains("native workspace subject differs")),
        "{:?}",
        refused.status
    );
    assert!(refused.effects.is_empty());
    let unregistered = f.dir.path().join("unregistered");
    std::fs::create_dir_all(unregistered.join(".tuic")).unwrap();
    std::fs::copy(
        task.join(".tuic/checks.toml"),
        unregistered.join(".tuic/checks.toml"),
    )
    .unwrap();
    let refused = f
        .host
        .verification_checks(
            &unregistered.canonicalize_verbatim().unwrap(),
            &["exact-tree".into()],
        )
        .unwrap_err();
    assert!(
        refused.contains("unknown host verification check: exact-tree"),
        "{refused}"
    );

    let run = ready(&f, run);
    let checked = f.dispatch(&run).await;
    let receipt = serde_json::to_value(checked.effects.values().next().unwrap()).unwrap();
    let check = &receipt["observation"]["outcome"]["result"]["outputs"]["receipt"];
    assert_eq!(check["checkId"], "exact-tree", "{receipt}");
    assert_eq!(check["argv"], json!(argv), "{receipt}");
    assert_eq!(check["exitCode"], 0, "{receipt}");
    assert_eq!(check["refName"], "refs/heads/task", "{receipt}");
    assert_eq!(check["commit"], pin.commit, "{receipt}");
    assert_eq!(check["tree"], pin.tree, "{receipt}");
    assert_eq!(
        std::fs::read_to_string(common.join("artifact.txt")).unwrap(),
        "common checkout stays untouched"
    );
}
