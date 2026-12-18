//! Built-in neutral workflow templates. A template is an ordinary catalog
//! definition: the Designer opens it as a new unsaved draft, and the user edits,
//! saves, publishes and binds it like any other draft.
use super::model::EditorMetadata;
use crate::workflows::neutral_publication::NeutralDefinition;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NeutralTemplate {
    pub key: String,
    pub name: String,
    pub description: String,
    pub editor: EditorMetadata,
    pub definition: NeutralDefinition,
}

const SOURCES: &[&str] = &[
    include_str!("../templates/ledger-solve.json"),
    include_str!("../templates/github-issue-triage.json"),
    include_str!("../templates/github-issue-to-plan.json"),
    include_str!("../templates/github-pr-review.json"),
];

pub(crate) fn templates() -> Result<Vec<NeutralTemplate>, String> {
    let mut templates: Vec<NeutralTemplate> = SOURCES
        .iter()
        .map(|source| {
            serde_json::from_str(source).map_err(|e| format!("neutral workflow template: {e}"))
        })
        .collect::<Result<_, _>>()?;
    templates.push(ci_wait()?);
    Ok(templates)
}

/// A finite graph uses the existing durable waits, not a second poll scheduler.
/// The project must bind `project.ci.fix` to its own retained fix subflow before
/// publication; no unattended fix or credential grant is installed by a template.
fn ci_wait() -> Result<NeutralTemplate, String> {
    use serde_json::{Value, json};
    const POLLS: usize = 10;
    let input = |field: &str| json!({"source":"workflow_input", "field":field});
    let field = |kind: &str| json!({"value_type":kind,"required":true,"default":null});
    let mut nodes = serde_json::Map::from_iter([
        ("start".into(), json!({"type":"start"})),
        ("passed".into(), json!({"type":"end", "outcome":"passed"})),
        ("blocked".into(), json!({"type":"end", "outcome":"blocked"})),
        ("timeout".into(), json!({"type":"end", "outcome":"timeout"})),
        ("fix".into(), json!({"type":"activity", "activity":POLLS})),
        (
            "fix_started".into(),
            json!({"type":"end", "outcome":"fix_started"}),
        ),
    ]);
    let mut edges = serde_json::Map::from_iter([
        ("start".into(), json!({"next":"poll_0"})),
        ("fix".into(), json!({"ok":"fix_started"})),
    ]);
    let mut instances = Vec::new();
    let mut bindings = serde_json::Map::new();
    for ordinal in 0..POLLS {
        let poll = format!("poll_{ordinal}");
        let wait = format!("wait_{ordinal}");
        nodes.insert(poll.clone(), json!({"type":"activity", "activity":ordinal}));
        let pending = if ordinal + 1 == POLLS {
            "timeout".into()
        } else {
            wait.clone()
        };
        edges.insert(
            poll,
            json!({"passed":"passed", "pending":pending, "failed":"fix",
            "blocked":"blocked", "stale":"blocked", "unavailable":"blocked", "timeout":"blocked"}),
        );
        if ordinal + 1 < POLLS {
            nodes.insert(wait.clone(), json!({"type":"wait", "duration_ms":30000}));
            edges.insert(wait, json!({"next":format!("poll_{}", ordinal + 1)}));
        }
        instances.push(json!({"descriptor":{"namespace":"github", "name":"pull_request.check_gate", "version":1},
            "config":{}, "execution_policy":"local"}));
        bindings.insert(ordinal.to_string(), json!({"repository":input("repository"),
            "number":input("number"),"head":input("head"),"required_checks":input("required_checks")}));
    }
    instances.push(
        json!({"descriptor":{"namespace":"project", "name":"ci.fix", "version":1},
        "config":{}, "execution_policy":"local"}),
    );
    bindings.insert(
        POLLS.to_string(),
        json!({"repository":input("repository"),
        "number":input("number"),"head":input("head")}),
    );
    let value: Value = json!({
        "key":"github-ci-wait", "name":"GitHub CI wait",
        "description":"Poll exact-head checks at most ten times, 30 seconds apart. Pending waits; failed checks call the project.ci.fix operation with repository, number and head. Bind that operation to your fix subflow with an ok return before publishing. Head movement or unavailable evidence blocks. Saving this definition also allows reuse as a subflow.",
        "editor":{"labels":{},"presets":{}},
        "definition":{
            "inputs":{"fields":{"repository":field("string"),"number":field("integer"),
                "head":field("string"),"required_checks":field("array")}},
            "subject":null,"outputs":{"fields":{}},
            "outcomes":["passed","blocked","timeout","fix_started"],
            "instances":instances,"input_bindings":bindings,"output_bindings":{},
            "conditions":{},"collections":{},"loops":{},"forks":{},"subflows":[],
            "control":{"nodes":nodes,"edges":edges},
        },
    });
    serde_json::from_value(value).map_err(|e| format!("CI wait template: {e}"))
}

#[cfg(test)]
mod ledger_tests {
    use super::*;
    use crate::workflows::catalog::WorkflowCatalog;

    #[test]
    fn ledger_template_validates_with_captured_script_contract() {
        // Catch catalog omissions, malformed schema/projection bindings and
        // undeclared graph ports before the Designer offers a broken template.
        let template = templates()
            .unwrap()
            .into_iter()
            .find(|template| template.key == "ledger-solve")
            .unwrap();
        let mut author: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../scripts/workflows/ledger-step.operation.json"
        ))
        .unwrap();
        author["script"]["source"] = serde_json::json!({
            "type": "text",
            "text": include_str!("../../../../scripts/workflows/ledger_step.py")
        });
        let script: super::super::scripts::ScriptAuthoring =
            serde_json::from_value(author["script"].clone()).unwrap();
        let descriptor = script.capture("unused-for-inline-source").unwrap();
        let handlers = [descriptor.handler.clone()].into();
        let mut catalog = WorkflowCatalog::new();
        let missing = super::super::validation::validate(&template.definition, &catalog, &handlers);
        assert!(!missing.valid);
        catalog.register(descriptor).unwrap();
        let validation =
            super::super::validation::validate(&template.definition, &catalog, &handlers);
        assert!(validation.valid, "{:?}", validation.diagnostics);
    }
}
