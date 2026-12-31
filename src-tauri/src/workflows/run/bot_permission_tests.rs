//! Test nucleus, N3: what a run of the Orchestrator writes to GitHub without a
//! question. Child of `delivery_workspace_tests` to share its delivery fixture.
use super::*;
use crate::bots::{Bot, DeliveryLimit, ReviewLimit};
use crate::github_pr_api::PrApi;
use crate::workflows::github_trigger::{GithubResource, GithubSnapshot};
use crate::workflows::run::RunStore;
use crate::workflows::run::bot_permission::{Permission, check};
use crate::workflows::run::native_agent_test_support::invocation;
use crate::workflows::run::native_github::approval::{Head, review_is_enough};
use crate::workflows::run::native_github::origin::{is_update, updated_from};
use crate::workflows::run::neutral_effects::{
    EffectCommand, EffectObservation, EffectOutcome, EffectQuestion, NeutralEffect,
};
use crate::workflows::run::neutral_execution::NeutralResult;
use crate::workflows::run::neutral_runtime::{NeutralHost, NeutralInvocation};
use crate::workflows::trigger::{
    NeutralTriggerBinding, TriggerBindingDraft, TriggerMapping, TriggerSource,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const WRITE: &str = "native.publication.github";
const RERUN: &str = "installed.github.pull_request.rerun_failed";
const UPDATE: &str = "installed.github.pull_request.update_branch";

/// `covered` is the only answer that writes without a question.
fn decision(store: &RunStore, run: &str, invocation: &NeutralInvocation) -> &'static str {
    match check(store, &store.neutral_run(run).unwrap(), invocation).unwrap() {
        Permission::Covered(_) => "covered",
        Permission::Refused => "refused",
        Permission::Ordinary => "ordinary",
    }
}

fn orchestrator(folder: &str) -> Bot {
    let input = json!({
        "name":"Orchestrator", "botType":"orchestrator", "harness":"ego",
        "runConfig":{"name":"bot", "command":"ego", "args":["acp"]},
        "repositoryScope":"all_registered_read_write", "workingFolder":folder,
        "notesFolder":folder, "boundary":"Deliver", "triggersPaused":true,
        "contractVersion":"1", "currentSessionBinding":null
    });
    crate::bots::create_at(
        &crate::db::path(crate::db::TUIC_DB),
        serde_json::from_value(input).unwrap(),
        1,
    )
    .unwrap()
}

fn started_by(store: &RunStore, run: &str, bot: &Bot) {
    store
        .trigger_connection()
        .unwrap()
        .execute(
            "UPDATE neutral_workflow_runs SET initiating_session=?2 WHERE id=?1",
            rusqlite::params![run, bot.id],
        )
        .unwrap();
}

/// A finished delivery: only its own commit, on its own new branch.
fn push_outside_the_permission_is_refused(
    store: &RunStore,
    project: &str,
    run: &NeutralExecution,
    bot: &Bot,
) {
    let delivery = crate::workflows::run::delivery_checkout::published(store, &run.run.id)
        .unwrap()
        .unwrap();
    let step = &run.effects.values().next().unwrap().invocation;
    let ask = |action: &Value, commit: &str| {
        let mut invocation = step.clone();
        invocation.descriptor.handler.name = WRITE.into();
        invocation.inputs = BTreeMap::from([(
            "request".to_owned(),
            json!({"account":"a", "repository":"o/r", "commit":commit, "tree":delivery.tree,
                "action":action}),
        )]);
        decision(store, &run.run.id, &invocation)
    };
    let (branch, commit) = (delivery.branch.as_str(), delivery.commit.as_str());
    let push = json!({"type":"push_branch", "branch":branch});
    assert_eq!(ask(&push, commit), "ordinary", "a run of a person asks");
    started_by(store, &run.run.id, bot);
    assert_eq!(ask(&push, commit), "refused", "no delivery is allowed");
    let publication = &run.run.request.publication;
    let pin = |revision: i64| DeliveryLimit {
        id: publication.id.clone(),
        revision,
        ..Default::default()
    };
    let allow = |limit| crate::bots::set_delivery_limit(&bot.id, project, limit).unwrap();
    let publish = |on| {
        crate::bots::set_publication_limit(&bot.id, project, Some(on), None).unwrap();
    };
    allow(Some(pin(publication.revision)));
    assert_eq!(ask(&push, commit), "refused", "off by default");
    publish(true);
    assert_eq!(ask(&push, commit), "covered");
    let other = "c".repeat(40);
    for (action, commit) in [
        (json!({"type":"push_branch", "branch":"main"}), commit),
        (
            json!({"type":"push_branch", "branch":"delivery/other-12345678"}),
            commit,
        ),
        (push.clone(), other.as_str()),
        (
            json!({"type":"push_branch", "branch":branch, "pr":{"number":7, "head":other}}),
            commit,
        ),
        (json!({"type":"mark_ready", "number":7}), commit),
        (json!({"type":"merge_pr", "number":7}), commit),
        (json!({"type":"delete_branch", "branch":branch}), commit),
        (json!({"type":"comment", "number":7, "body":"b"}), commit),
    ] {
        assert_eq!(ask(&action, commit), "refused", "{action} of {commit}");
    }
    publish(false);
    assert_eq!(ask(&push, commit), "refused", "switched off");
    publish(true);
    allow(Some(pin(publication.revision + 1)));
    assert_eq!(ask(&push, commit), "refused", "another revision is allowed");
    allow(None);
    assert_eq!(ask(&push, commit), "refused", "the delivery is withdrawn");
}

/// A review of pull request 7: only the allowed workflow at its allowed revision,
/// and the merge and the repairs only for the head that it examines.
async fn merge_outside_the_permission_is_refused(bot: &Bot) {
    let mut f = Fixture::new();
    // Bot-started reviews use the Owner execution ceiling and retain the bot
    // separately as initiating_session, as in start_pr_review.
    f.context = crate::workflows::run::native_operations::NativeContext::capture(
        &f.state,
        crate::workflows::run::NativeCaller::Owner,
        f.context.workspace_path(),
        vec!["exact-tree".into()],
    )
    .unwrap();
    let store = &f.owner.store;
    let head = git_output(f.context.workspace_path(), &["rev-parse", "HEAD"]).unwrap();
    let snapshot = GithubSnapshot {
        repository: "owner/repo".into(),
        number: 7,
        kind: GithubResource::PullRequest,
        open: true,
        title: "Review".into(),
        material_digest: "material".into(),
        labels: BTreeSet::new(),
        head: Some(head.clone()),
        base: Some("b".repeat(40)),
        base_ref: Some("main".into()),
        updated_at: "2026-12-28T12:00:00Z".into(),
        actor: None,
    };
    let placeholder = f.start("workspace.pin", json!({}));
    let project = placeholder.publication.project.clone();
    let event = store.normalize_github(snapshot, None).unwrap().remove(0);
    let request = placeholder.run.request.clone();
    let intent = store
        .reserve_trigger(&project, "review", event, request, "")
        .unwrap();
    let merge = json!({"account":"default", "repository":"owner/repo", "commit":head,
        "tree":"b".repeat(40), "action":{"type":"merge_pr", "number":7}});
    let run = f.start_triggered("publication.github", merge.clone(), &intent.receipt);
    store.trigger_started(&intent, &run.run.id).unwrap();
    let binding = NeutralTriggerBinding {
        draft: TriggerBindingDraft {
            standing_grant: None,
            id: "review".into(),
            publication: run.run.request.publication.clone(),
            source: TriggerSource::Github,
            schedule: None,
            kind: "pull_request".into(),
            resource_prefix: "github:owner/repo/".into(),
            events: BTreeSet::new(),
            filters: BTreeMap::new(),
            ignored_actors: BTreeSet::new(),
            mapping: TriggerMapping {
                inputs: BTreeMap::new(),
                subject: BTreeMap::new(),
            },
            limits: run.run.request.limits.clone(),
        },
        revision: 4,
        enabled: false,
        refusal_reason: None,
    };
    WorkflowStore::open()
        .unwrap()
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO neutral_trigger_bindings(project,id,revision,document) VALUES(?1,?2,?3,?4)",
            rusqlite::params![project, "review", 4, serde_json::to_string(&binding).unwrap()],
        )
        .unwrap();
    let ask = |handler: &str, inputs: Value| {
        let mut invocation = invocation(&run);
        invocation.descriptor.handler.name = handler.into();
        invocation.inputs = serde_json::from_value(inputs).unwrap();
        decision(store, &run.run.id, &invocation)
    };
    // Catches the captured installed publisher asking even though the same
    // bot/project/binding/head grant covers the legacy publisher.
    let installed_review = |repository: &str, number: u64, head: &str, event: &str| {
        use crate::workflows::run::neutral_github_review::{Operation, descriptor};
        let mut step = invocation(&run);
        step.descriptor = descriptor(Operation::Review);
        step.instance.descriptor = step.descriptor.id.clone();
        step.instance.execution_policy = "local".into();
        step.inputs = serde_json::from_value(json!({
            "repository":repository, "number":number, "head":head,
            "base":"b".repeat(40), "body":"Exact-head review", "event":event
        }))
        .unwrap();
        f.host
            .prepare(&step)
            .unwrap()
            .approval
            .map(|question| question.title)
    };
    let question = Some("Run exact installed.github.pull_request.review operation?".to_owned());
    let merge = || json!({"request": merge});
    let review = || {
        let mut request = merge();
        request["request"]["action"] = json!({
            "type":"review", "number":7, "base":"b".repeat(40),
            "review":{"fence":invocation(&run).fence, "digest":"review"},
            "body":"Reviewed", "verdict":"APPROVE"
        });
        request
    };
    let repair =
        |number: u64, head: &str| json!({"repository":"owner/repo", "number":number, "head":head});
    assert_eq!(ask(WRITE, merge()), "ordinary", "a run of a person asks");
    assert_eq!(
        ask(WRITE, review()),
        "ordinary",
        "a person's review still asks"
    );
    assert_eq!(
        installed_review("owner/repo", 7, &head, "COMMENT"),
        question,
        "an ordinary caller still gets the installed publication question"
    );
    started_by(store, &run.run.id, bot);
    assert_eq!(ask(WRITE, merge()), "refused", "no delivery is allowed");
    let limit = DeliveryLimit {
        id: "delivery".into(),
        revision: 1,
        publish: true,
        ..Default::default()
    };
    crate::bots::set_delivery_limit(&bot.id, &project, Some(limit)).unwrap();
    let allow = |binding: Option<(&str, i64)>| {
        let review = binding.map(|(binding, revision)| ReviewLimit {
            binding: binding.into(),
            revision,
        });
        crate::bots::set_publication_limit(&bot.id, &project, None, Some(review)).unwrap();
    };
    assert_eq!(ask(WRITE, merge()), "refused", "off by default");
    assert_eq!(
        ask(WRITE, review()),
        "refused",
        "review publication is off by default"
    );
    assert_eq!(
        installed_review("owner/repo", 7, &head, "COMMENT"),
        question
    );
    allow(Some(("review", 3)));
    assert_eq!(
        ask(WRITE, merge()),
        "refused",
        "another revision is allowed"
    );
    assert_eq!(
        ask(WRITE, review()),
        "refused",
        "a review of another workflow revision asks"
    );
    assert_eq!(
        installed_review("owner/repo", 7, &head, "COMMENT"),
        question,
        "a different workflow revision does not cover the installed publisher"
    );
    allow(Some(("other", 4)));
    assert_eq!(
        ask(WRITE, merge()),
        "refused",
        "another workflow is allowed"
    );
    assert_eq!(
        ask(WRITE, review()),
        "refused",
        "a review of another workflow asks"
    );
    assert_eq!(
        installed_review("owner/repo", 7, &head, "COMMENT"),
        question,
        "a different workflow does not cover the installed publisher"
    );
    allow(Some(("review", 4)));
    assert_eq!(ask(WRITE, merge()), "covered");
    assert_eq!(
        ask(WRITE, review()),
        "covered",
        "Review and merge covers publishing its review"
    );
    for event in ["COMMENT", "APPROVE", "REQUEST_CHANGES"] {
        assert_eq!(
            installed_review("owner/repo", 7, &head, event),
            None,
            "the selected review grant covers installed {event} publication"
        );
    }
    let other_head = "c".repeat(40);
    for (repository, number, commit) in [
        ("owner/other", 7, head.as_str()),
        ("owner/repo", 8, head.as_str()),
        ("owner/repo", 7, other_head.as_str()),
    ] {
        assert_eq!(
            installed_review(repository, number, commit, "COMMENT"),
            question,
            "the installed publisher still asks outside its exact PR/head"
        );
    }
    for (pointer, value) in [
        ("/request/repository", json!("owner/other")),
        ("/request/action/number", json!(8)),
        ("/request/commit", json!("c".repeat(40))),
    ] {
        let mut other = review();
        *other.pointer_mut(pointer).unwrap() = value;
        assert_eq!(ask(WRITE, other), "ordinary", "review of another {pointer}");
    }
    allow(None);
    assert_eq!(
        installed_review("owner/repo", 7, &head, "COMMENT"),
        question,
        "withdrawal affects the next installed review preparation"
    );
    assert_eq!(
        ask(WRITE, review()),
        "refused",
        "withdrawal affects the next review write"
    );
    allow(Some(("review", 4)));
    for (pointer, value) in [
        ("/request/action/number", json!(8)),
        ("/request/commit", json!("c".repeat(40))),
    ] {
        let mut other = merge();
        *other.pointer_mut(pointer).unwrap() = value;
        assert_eq!(ask(WRITE, other), "ordinary", "another {pointer}");
    }
    let push = json!({"account":"default", "repository":"owner/repo", "commit":head,
        "tree":"b".repeat(40), "action":{"type":"push_branch", "branch":"main"}});
    assert_eq!(
        ask(WRITE, json!({"request": push})),
        "ordinary",
        "a review asks before a push"
    );
    for handler in [RERUN, UPDATE] {
        assert_eq!(ask(handler, repair(7, &head)), "covered", "{handler}");
        assert_eq!(
            ask(handler, repair(8, &head)),
            "ordinary",
            "{handler}: another pull request"
        );
        assert_eq!(
            ask(handler, repair(7, &"c".repeat(40))),
            "ordinary",
            "{handler}: another head"
        );
    }
    merge_without_an_approval_is_refused(&f, &run.run.id, &head, &allow).await;
    // Catches: the permission starts to cover a step that already waits for an answer,
    // its preparation loses the question, and the yes of the Owner never starts it.
    allow(Some(("review", 4)));
    let step = invocation(&run);
    let mut asked = f.host.prepare(&step).unwrap();
    assert_eq!(asked.approval, None, "the permission covers the step");
    asked.approval = Some(EffectQuestion {
        revision: 1,
        title: "Run exact native.publication.github operation?".into(),
        deadline_ms: run.deadline_ms,
    });
    let effect = NeutralEffect::prepare(step.clone(), asked.clone()).unwrap();
    f.owner
        .neutral_effect_command(
            &run.run.id,
            EffectCommand::Prepare {
                effect: Box::new(effect),
            },
        )
        .unwrap();
    assert_eq!(
        f.host.prepare(&step).unwrap(),
        asked,
        "a question asked before the permission keeps its answer"
    );
    allow(None);
    assert_eq!(ask(WRITE, merge()), "refused", "the review is withdrawn");
}

/// What GitHub answers about pull request 7 and its base branch.
struct GitHub(Value);
#[allow(clippy::unused_async_trait_impl)]
impl PrApi for GitHub {
    async fn graphql(&self, _: &str, _: Value) -> Result<Value, String> {
        Ok(
            json!({"data":{"viewer":{"login":self.0["account"]}, "repository":{
                "ref":{"refUpdateRule":self.0["protection"]},
                "pullRequest":{"latestOpinionatedReviews":self.0["opinions"]},
            }}}),
        )
    }
    async fn rest(&self, method: &str, endpoint: &str, _: Value) -> Result<Value, String> {
        let answer = match (method, endpoint) {
            ("GET", "branches/main") => &self.0["branch"],
            ("GET", "rules/branches/main?per_page=100") => &self.0["rules"],
            ("GET", "compare/merged...main?per_page=1") => &self.0["compared"],
            ("GET", endpoint) if endpoint.starts_with("commits/") => &self.0["commit"],
            _ => return Err(format!("unexpected {method} {endpoint}")),
        };
        if answer.is_null() {
            Err("403".into())
        } else {
            Ok(answer.clone())
        }
    }
}

/// The receipt of a delivery step that sent `commit` to GitHub.
async fn written(
    f: &Fixture,
    action: Value,
    number: Option<u64>,
    commit: &str,
) -> NeutralExecution {
    let git = |object: &str| git_output(f.context.workspace_path(), &["rev-parse", object]);
    let request = json!({"account":"default", "repository":"owner/repo",
        "commit":git("HEAD").unwrap(), "tree":git("HEAD^{tree}").unwrap(),
        "action":open("delivery/own")});
    let run = f.start("publication.github", request);
    let run = crate::workflows::run::native_issue_tests::approved(f, &run).await;
    let receipt = json!({"account":"default", "repository":"owner/repo", "commit":commit,
        "action":action, "number":number});
    let observation = EffectObservation {
        stopped: true,
        outcome: EffectOutcome::Completed {
            result: NeutralResult::Completed {
                outcome: "ok".into(),
                outputs: BTreeMap::from([("receipt".into(), receipt)]),
            },
        },
    };
    let key = run.effects.values().next().unwrap().key.clone();
    let run = f
        .owner
        .neutral_effect_command(&run.run.id, EffectCommand::Observe { key, observation })
        .unwrap();
    f.owner
        .store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO native_worker_allocations(run,owner,branch) VALUES(?1,'story-delivery','delivery/any')",
            [&run.run.id],
        )
        .unwrap();
    run
}

fn open(branch: &str) -> Value {
    json!({"type":"open_pr", "branch":branch, "base":"main", "title":"t", "body":"b"})
}

/// Set the binding and the revision of the review that the bot may use, or withdraw it.
type Allow<'a> = dyn Fn(Option<(&str, i64)>) + 'a;

/// The review of TUIC replaces the approval on GitHub only for a pull request that a
/// delivery opened and nobody else changed, at the reviewed head, where the repository
/// requires no approval.
async fn merge_without_an_approval_is_refused(
    f: &Fixture,
    run: &str,
    head: &str,
    allow: &Allow<'_>,
) {
    let github = json!({
        "policy":{
            "number":7, "state":"OPEN", "isDraft":false, "headRefOid":head,
            "baseRefOid":"b".repeat(40), "baseRefName":"main", "mergeStateStatus":"CLEAN",
            "reviewDecision":null, "headRefName":"delivery/own",
            "headRepository":{"nameWithOwner":"owner/repo"},
            "commits":{"nodes":[{"commit":{"oid":head, "statusCheckRollup":{"state":"SUCCESS"}}}]},
            "latestReviews":{"nodes":[], "pageInfo":{"hasNextPage":false}},
        },
        "branch":{"name":"main", "protected":true, "protection":{"enabled":true}},
        "protection":{"requiredApprovingReviewCount":null, "requiresCodeOwnerReviews":false},
        "rules":[{"type":"deletion"}, {"type":"pull_request", "parameters":{
            "required_approving_review_count":0, "require_code_owner_review":false,
            "require_last_push_approval":false, "required_reviewers":[]}}],
        "opinions":{"nodes":[], "pageInfo":{"hasNextPage":false}},
        "account":"tuic", "compared":{"behind_by":0},
        "commit":{"sha":head, "parents":[{"sha":"previous"}, {"sha":"merged"}],
            "author":{"login":"tuic"}, "committer":{"login":"web-flow"},
            "commit":{"verification":{"verified":true}}},
    });
    let enough = async |github: &Value, number: u64, commit: &str| {
        let head = Head {
            account: "default",
            repository: "owner/repo",
            number,
            commit,
        };
        let api = GitHub(github.clone());
        review_is_enough(&api, &f.owner.store, run, &head, &github["policy"])
            .await
            .unwrap()
    };
    let changed = |pointer: &str, value: &Value| {
        let mut github = github.clone();
        *github.pointer_mut(pointer).unwrap() = value.clone();
        github
    };
    assert!(!enough(&github, 7, head).await, "no delivery opened it");
    let (first, foreign) = ("d".repeat(40), "e".repeat(40));
    written(f, open("delivery/own"), Some(8), head).await;
    assert!(!enough(&github, 7, head).await, "it opened another one");
    written(f, open("delivery/other"), Some(7), head).await;
    assert!(!enough(&github, 7, head).await, "it has another branch");
    written(f, open("delivery/own"), Some(7), &first).await;
    assert!(!enough(&github, 7, head).await, "another person pushed");
    let fix = json!({"type":"push_branch", "branch":"delivery/own",
        "pr":{"number":7, "head":foreign}});
    let run_of_fix = written(f, fix, None, head).await;
    assert!(
        !enough(&github, 7, head).await,
        "a correction of the commit of another person"
    );
    written(f, open("delivery/own"), Some(7), &foreign).await;
    assert!(
        enough(&github, 7, head).await,
        "a delivery opened it and a delivery corrected it"
    );
    branch_update_of_another_is_refused(&github, head, &run_of_fix).await;
    assert!(!enough(&github, 8, head).await, "another pull request");
    let moved = "c".repeat(40);
    assert!(!enough(&github, 7, &moved).await, "another head");
    let rule = "/rules/1/parameters";
    for (pointer, value) in [
        ("/policy/headRefName".to_owned(), json!("feature")),
        ("/policy/headRefOid".to_owned(), json!(moved)),
        (
            "/policy/headRepository/nameWithOwner".to_owned(),
            json!("fork/repo"),
        ),
        ("/policy/mergeStateStatus".to_owned(), json!("BEHIND")),
        ("/policy/mergeStateStatus".to_owned(), json!("BLOCKED")),
        (
            "/policy/commits/nodes/0/commit/statusCheckRollup/state".to_owned(),
            json!("PENDING"),
        ),
        (
            "/policy/reviewDecision".to_owned(),
            json!("REVIEW_REQUIRED"),
        ),
        // An approval of an older head, and no readable count of required ones.
        ("/policy/reviewDecision".to_owned(), json!("APPROVED")),
        (
            "/policy/reviewDecision".to_owned(),
            json!("CHANGES_REQUESTED"),
        ),
        (
            "/opinions/nodes".to_owned(),
            json!([{"state":"CHANGES_REQUESTED"}]),
        ),
        ("/opinions/pageInfo/hasNextPage".to_owned(), json!(true)),
        ("/opinions".to_owned(), Value::Null),
        (
            "/protection/requiredApprovingReviewCount".to_owned(),
            json!(1),
        ),
        (
            "/protection/requiresCodeOwnerReviews".to_owned(),
            json!(true),
        ),
        (format!("{rule}/required_approving_review_count"), json!(1)),
        (format!("{rule}/require_code_owner_review"), json!(true)),
        (format!("{rule}/require_last_push_approval"), json!(true)),
        (
            format!("{rule}/required_reviewers"),
            json!([{"minimum_approvals":1}]),
        ),
        // What TUIC cannot read counts as required.
        ("/protection".to_owned(), Value::Null),
        ("/branch".to_owned(), Value::Null),
        ("/branch/name".to_owned(), json!("other")),
        ("/branch/protection".to_owned(), Value::Null),
        ("/rules".to_owned(), Value::Null),
        ("/rules".to_owned(), json!({})),
        (
            "/rules".to_owned(),
            json!(vec![json!({"type":"deletion"}); 100]),
        ),
        (rule.to_owned(), json!({})),
    ] {
        let github = changed(&pointer, &value);
        assert!(!enough(&github, 7, head).await, "{pointer} is {value}");
    }
    let mut approved = changed("/policy/reviewDecision", &json!("APPROVED"));
    approved["protection"]["requiredApprovingReviewCount"] = json!(0);
    assert!(enough(&approved, 7, head).await, "zero approvals required");
    allow(Some(("review", 3)));
    assert!(!enough(&github, 7, head).await, "another revision");
    allow(None);
    assert!(!enough(&github, 7, head).await, "the review is withdrawn");
}

/// GitHub makes the commit of a branch update: its shape and the accepted update of
/// the ledger must both match.
async fn branch_update_of_another_is_refused(github: &Value, commit: &str, run: &NeutralExecution) {
    let from = async |github: Value| updated_from(&GitHub(github), "main", commit).await;
    assert_eq!(from(github.clone()).await.as_deref(), Some("previous"));
    for (pointer, value) in [
        ("/commit/author/login", json!("other")),
        ("/commit/author", Value::Null),
        ("/account", Value::Null),
        ("/commit/committer/login", json!("tuic")),
        ("/commit/commit/verification/verified", json!(false)),
        ("/commit/parents", json!([{"sha":"previous"}])),
        ("/compared/behind_by", json!(1)),
        ("/compared", Value::Null),
        ("/commit", Value::Null),
    ] {
        let mut changed = github.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_eq!(from(changed).await, None, "{pointer}");
    }
    let mut effect = run.effects.values().next().unwrap().clone();
    let head = |number| Head {
        account: "default",
        repository: "owner/repo",
        number,
        commit,
    };
    let answer = |outcome: &str| {
        Some(EffectObservation {
            stopped: true,
            outcome: EffectOutcome::Completed {
                result: NeutralResult::Completed {
                    outcome: outcome.into(),
                    outputs: BTreeMap::new(),
                },
            },
        })
    };
    effect.invocation.descriptor.handler.name = UPDATE.into();
    effect.invocation.inputs =
        serde_json::from_value(json!({"repository":"owner/repo", "number":7, "head":"previous"}))
            .unwrap();
    effect.observation = answer("accepted");
    assert!(is_update(&effect, &head(7), "previous"));
    assert!(!is_update(&effect, &head(8), "previous"));
    assert!(!is_update(&effect, &head(7), "another"));
    effect.observation = answer("declined");
    assert!(!is_update(&effect, &head(7), "previous"));
    effect.observation = None;
    assert!(!is_update(&effect, &head(7), "previous"));
}

// Catches: a push or a merge of a bot without a question while the Owner did not
// allow it, for another branch, commit, revision or workflow, or after a withdrawal;
// and a merge without an approval on GitHub that is not of its own delivery, or that
// the repository can require.
#[tokio::test]
async fn unattended_push_and_merge_are_refused_outside_their_permission() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, _) = setup_two_files_with(&commands());
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    *f.owner.state.lock() = Arc::downgrade(&f.state);
    let story = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let run = settled(&f.owner, &start(&f.state, &project, &story, "permission")).await;
    assert!(delivered(&run), "{:?}", run.status);
    let bot = orchestrator(&project);
    push_outside_the_permission_is_refused(&f.owner.store, &project, &run, &bot);
    merge_outside_the_permission_is_refused(&bot).await;
}

/// Public delivery actions with a real retained graph and project grant. The
/// repository deliberately has no remote: a normal publication start must fail
/// at preflight, while a publication-off run must finish without touching GitHub.
fn intent_fixture(publish: bool) -> (Fixture, String, Bot) {
    let (mut f, project, _) = setup_two_files();
    if publish {
        let installed = f.host.catalog(&project).unwrap();
        let registry = f.host.registry();
        let context = f.host.publication_context(&project).unwrap();
        install(
            &WorkflowStore::open().unwrap(),
            &project,
            &installed,
            &registry,
            context.as_ref(),
            Settings {
                commands: &commands(),
                target: None,
                publish: true,
            },
            true,
        )
        .unwrap();
    }
    f.owner = RuntimeOwner::acquire(&crate::db::path(crate::db::WORKFLOW_RUNS_DB)).unwrap();
    f.owner.neutral_host(f.host.clone());
    f.state.workflow_runtime.attach_owner(f.owner.clone());
    *f.owner.state.lock() = Arc::downgrade(&f.state);
    crate::config::replace_repositories_for_test(json!({"repos":{&project:{}}})).unwrap();
    let bot = orchestrator(&project);
    let closure = crate::workflows::run::neutral_api::published_delivery(&f.state, &project)
        .unwrap()
        .unwrap();
    crate::bots::set_delivery_limit(
        &bot.id,
        &project,
        Some(DeliveryLimit {
            id: closure.root.id,
            revision: closure.root.revision,
            publish,
            ..Default::default()
        }),
    )
    .unwrap();
    (f, project, bot)
}

fn intent_action(f: &Fixture, project: &str, bot: &Bot, action: Value) -> Result<Value, String> {
    neutral_action(
        &f.state,
        project,
        serde_json::from_value(action).unwrap(),
        Some(NativeCaller::Agent(bot.id.clone())),
    )
    .map(|reply| serde_json::to_value(reply).unwrap())
}

// Catches: the request-off choice being lost at start, ledger reload or retry;
// publication effects running despite it; and a run-local choice changing the
// standing grant or suppressing the next normal request's publication preflight.
#[tokio::test]
async fn delivery_publication_off_is_retained_without_changing_the_grant() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, bot) = intent_fixture(true);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let policy = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"delivery_runs", "story":alpha, "include_policy":true}),
    )
    .unwrap();
    assert_eq!(policy["value"]["project"], project);
    assert_eq!(policy["value"]["policy"]["publication_enabled"], true);
    assert_eq!(policy["value"]["runs"], json!([]));
    let grant = crate::bots::get_at(&crate::db::path(crate::db::TUIC_DB), &bot.id)
        .unwrap()
        .delivery_limits;
    let reply = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery", "story":alpha, "key":"local", "publish":false}),
    )
    .unwrap();
    assert_eq!(
        reply["value"]["delivery_publication"],
        json!({"project":project,"enabled":false,"reason":"request_disabled"})
    );
    let compact = crate::workflows::neutral_api::agent_view::compact(reply.clone());
    assert_eq!(
        compact["value"]["delivery_publication"],
        reply["value"]["delivery_publication"]
    );
    let id = reply["value"]["snapshot"]["run"]["id"].as_str().unwrap();
    // Reopen the durable ledger instead of reusing the start receipt in memory.
    let restored = RunStore::open().unwrap().neutral_execution(id).unwrap();
    assert_eq!(
        restored.run.request.inputs["publication"],
        json!({"enabled":false})
    );
    assert_eq!(restored.run.inputs["publication"], json!({"enabled":false}));
    // An omitted choice on the same key resumes the recorded off choice.
    let resumed = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery", "story":alpha,"key":"local"}),
    )
    .unwrap();
    assert_eq!(resumed["value"]["snapshot"]["run"]["id"], id);
    assert_eq!(
        resumed["value"]["snapshot"]["run"]["request"]["inputs"]["publication"],
        json!({"enabled":false})
    );
    let done = settled(&f.owner, id).await;
    assert_eq!(
        done.status,
        NeutralStatus::Completed {
            outcome: "delivered".into()
        }
    );
    let delivery = crate::workflows::run::delivery_checkout::published(&f.owner.store, id)
        .unwrap()
        .unwrap();
    assert_eq!(
        git_output(
            f.context.workspace_path(),
            &["show", &format!("{}:alpha.txt", delivery.commit)]
        )
        .unwrap(),
        "2"
    );
    assert_eq!(
        crate::workflows::run::native_github::receipts(&f.owner.store, id)
            .unwrap()
            .len(),
        0
    );
    let writes: Vec<_> = done
        .effects
        .values()
        .filter(|effect| effect.invocation.descriptor.handler.name == "native.publication.github")
        .map(|effect| &effect.invocation.inputs)
        .collect();
    assert_eq!(
        writes,
        Vec::<&BTreeMap<String, Value>>::new(),
        "no push, PR, merge or publication effect"
    );
    assert_eq!(
        serde_json::to_value(
            crate::bots::get_at(&crate::db::path(crate::db::TUIC_DB), &bot.id)
                .unwrap()
                .delivery_limits
        )
        .unwrap(),
        serde_json::to_value(grant).unwrap()
    );
    let repeat = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery","story":alpha,"key":"local-again","publish":false}),
    )
    .unwrap_err();
    assert_eq!(
        repeat,
        format!(
            "{}{id}, key: local. Delivered without publication. Branch: {}, commit: {}. Publishing this result needs an Owner decision.",
            crate::workflows::neutral_api::refusal::DELIVERY_DONE,
            delivery.branch,
            delivery.commit
        )
    );
    let beta = scoped_story(&project, "Set beta to 2", "beta.txt");
    let normal = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery","story":beta,"key":"normal"}),
    )
    .unwrap_err();
    assert!(
        normal.starts_with(crate::workflows::neutral_api::refusal::DELIVERY_PUBLISH_UNAVAILABLE),
        "normal request still enters publication preflight: {normal}"
    );
}

// Catches: an unsupported publication input being injected into an older/local
// graph, a true request enabling publication beyond the grant, and policy reads
// leaking the settings of a registered project that the bot has no grant for.
#[tokio::test]
async fn delivery_publication_off_accepts_a_graph_without_publication_and_scopes_policy() {
    let config = scratch_config();
    let _guard = crate::config::set_config_dir_override(config.path().into());
    let (f, project, bot) = intent_fixture(false);
    let alpha = scoped_story(&project, "Set alpha to 2", "alpha.txt");
    let unchanged = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"delivery_runs","story":alpha}),
    )
    .unwrap();
    assert_eq!(unchanged, json!({"type":"delivery_runs","value":[]}));
    let policy = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"delivery_runs","story":alpha,"include_policy":true}),
    )
    .unwrap();
    assert_eq!(policy["value"]["policy"]["project"], project);
    assert_eq!(policy["value"]["policy"]["publication_enabled"], false);
    let refused = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery","story":alpha,"key":"enable","publish":true}),
    )
    .unwrap_err();
    assert_eq!(
        refused,
        "start_delivery publish accepts only false; omit it to use the standing publication permission"
    );
    let other = scratch_config();
    let other_path = other.path().to_str().unwrap();
    crate::config::replace_repositories_for_test(json!({"repos":{&project:{},other_path:{}}}))
        .unwrap();
    let denied = intent_action(
        &f,
        other_path,
        &bot,
        json!({"action":"delivery_runs","story":"unstarted","include_policy":true}),
    )
    .unwrap_err();
    assert_eq!(
        denied,
        crate::workflows::neutral_api::refusal::DELIVERY_LIMIT_DENIED
    );
    let reply = intent_action(
        &f,
        &project,
        &bot,
        json!({"action":"start_delivery","story":alpha,"key":"local","publish":false}),
    )
    .unwrap();
    assert_eq!(
        reply["value"]["delivery_publication"],
        json!({"project":project,"enabled":false,"reason":"workflow_has_no_publication"})
    );
    assert_eq!(
        reply["value"]["snapshot"]["run"]["request"]["inputs"].get("publication"),
        None
    );
    let id = reply["value"]["snapshot"]["run"]["id"].as_str().unwrap();
    let done = settled(&f.owner, id).await;
    assert_eq!(
        done.status,
        NeutralStatus::Completed {
            outcome: "delivered".into()
        }
    );
}
