//! Delivery acceptance C after the legacy conversion tests were deleted: the
//! review gate, not only the verify gate, must route back to the fix owner,
//! and a repeated start must never deliver twice. Child of `plan_delivery_tests`
//! to share its fixture; only the agent commands are local test programs.
use super::*;

/// Appends the whole prompt to the log (record separator `\x1e`), then fixes.
const RECORDING_IMPLEMENT: &str = "import sys\np=sys.stdin.read()\nopen(sys.argv[1],'a').write(p+'\\x1e')\nopen('feature.txt','w').write('fixed')\n";

fn prompts(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .split('\x1e')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// A reviewer that answers FIX with `finding` the first `rejections` times.
fn reviewer(state: &Path, rejections: usize, finding: &str) -> Vec<String> {
    let script = "import sys\nsys.stdin.read()\nn=int(open(sys.argv[1]).read()) if __import__('os').path.exists(sys.argv[1]) else 0\nopen(sys.argv[1],'w').write(str(n+1))\nprint(('FIX\\n'+sys.argv[3]) if n<int(sys.argv[2]) else 'APPROVE')\n";
    python(
        script,
        &[state.to_str().unwrap(), &rejections.to_string(), finding],
    )
}

fn recording(log: &Path, review: Vec<String>) -> Commands {
    Commands {
        implement: python(RECORDING_IMPLEMENT, &[log.to_str().unwrap()]),
        verify: python(VERIFY, &[]),
        review,
    }
}

// Catches: a reviewer that never approves still delivering when the budget is
// spent (review treated as advisory), or looping past the bounded attempts.
#[tokio::test]
async fn review_that_never_approves_ends_blocked_after_the_bounded_attempts_without_a_commit() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let path = f.context.workspace_path().to_owned();
    let log = f.dir.path().join("implement.log");
    let review = reviewer(&f.dir.path().join("review.count"), 99, "still-wrong");
    install_with(&f, &project, &recording(&log, review));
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
        super::super::delivery_checkout::stop_reason(&run).as_deref(),
        Some("The review did not approve the change: still-wrong")
    );
    assert_eq!(prompts(&log).len(), 3, "every bounded attempt ran, no more");
    assert_eq!(commit_count(&path), before);
    assert!(
        run.effects
            .values()
            .all(|e| e.invocation.descriptor.id.name != "deliver")
    );
}

// Catches omitted additions/truncated input, review after failed verification,
// and an implicit whitespace-only verification policy.
#[tokio::test]
async fn delivery_gates_review_complete_candidate_and_skip_failed_verification() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project) = setup();
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    let review_log = f.dir.path().join("complete-review.txt");
    let mut commands = Commands {
        implement: python(
            "import sys\nsys.stdin.read()\nopen('feature.txt','w').write('fixed')\nopen('addition.txt','w').write('BEGIN-CANDIDATE\\n'+'x'*10000+'\\nEND-CANDIDATE\\n')",
            &[],
        ),
        verify: python(VERIFY, &[]),
        review: python(
            "import sys\np=sys.stdin.read()\nopen(sys.argv[1],'w').write(p)\nassert 'BEGIN-CANDIDATE' in p and 'END-CANDIDATE' in p and 'addition.txt' in p\nprint('APPROVE')",
            &[review_log.to_str().unwrap()],
        ),
    };
    install_with(&f, &project, &commands);
    let story_id = story(&project);
    let run = settled(&f.owner, &start(&f.state, &project, &story_id, "complete")).await;
    assert!(delivered(&run), "{:?}", run.status);
    let prompt = std::fs::read_to_string(&review_log).unwrap();
    assert!(prompt.len() > 10000);
    assert!(prompt.contains("BEGIN-CANDIDATE") && prompt.contains("END-CANDIDATE"));

    // A distinct installed publication exercises the failed branch without a
    // reviewer process or review effect, while retaining bounded corrections.
    let (failed, failed_project) = setup();
    failed
        .state
        .workflow_runtime
        .attach_owner(failed.owner.clone());
    commands.verify = python("import sys; sys.exit(1)", &[]);
    install_with(&failed, &failed_project, &commands);
    let failed_story = story(&failed_project);
    let failed_run = settled(
        &failed.owner,
        &start(&failed.state, &failed_project, &failed_story, "failed"),
    )
    .await;
    assert_eq!(
        failed_run.status,
        NeutralStatus::Completed {
            outcome: "blocked".into()
        }
    );
    assert!(
        failed_run
            .effects
            .values()
            .all(|effect| effect.invocation.descriptor.id.name != "review")
    );

    let (implicit, implicit_project) = setup();
    implicit
        .state
        .workflow_runtime
        .attach_owner(implicit.owner.clone());
    install_with(&implicit, &implicit_project, &Commands::default());
    let implicit_story = story(&implicit_project);
    let Err(error) = neutral_action(
        &implicit.state,
        &implicit_project,
        NeutralAction::StartDelivery {
            publish: None,
            pull_request: None,
            target_branch: None,
            verify_command: None,
            story: implicit_story.clone(),
            key: "implicit".into(),
        },
        Some(super::NativeCaller::Owner),
    ) else {
        panic!("a missing verification policy must ask for the project command");
    };
    assert_eq!(
        error,
        crate::workflows::neutral_api::refusal::DELIVERY_VERIFICATION_REQUIRED
    );
    let reply = neutral_action(
        &implicit.state,
        &implicit_project,
        NeutralAction::StartDelivery {
            publish: None,
            pull_request: None,
            target_branch: None,
            verify_command: Some(python("print('new policy')", &[])),
            story: implicit_story,
            key: "implicit".into(),
        },
        Some(super::NativeCaller::Owner),
    )
    .unwrap();
    let reply = serde_json::to_value(reply).unwrap();
    assert_eq!(reply["type"], json!("inspection"));
}
