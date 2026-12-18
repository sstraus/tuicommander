use super::super::catalog::{ActivityDescriptor, ActivityInstance};
use super::super::neutral_publication::{NeutralDefinition, NeutralPublication};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum NeutralAction {
    TriggerSchema {
        source: super::super::trigger::TriggerSource,
        kind: String,
    },
    TriggerBindings {},
    /// Built-in definitions the Designer opens as a new draft.
    Templates {},
    SaveTriggerBinding {
        expected_revision: i64,
        draft: super::super::trigger::TriggerBindingDraft,
    },
    EnableTriggerBinding {
        id: String,
        expected_revision: i64,
        enabled: bool,
        acknowledged_overlaps: std::collections::BTreeMap<String, i64>,
    },
    PreviewTriggerMapping {
        draft: super::super::trigger::TriggerBindingDraft,
        snapshot: super::super::trigger::TriggerEvent,
    },
    ReplayTrigger {
        binding_id: String,
        resource: String,
        /// Empty or absent: the latest generation retained for the resource,
        /// so an operator can run a binding on one issue by hand.
        #[serde(default)]
        generation: String,
        replay_id: String,
    },
    Catalog {},
    CorrectionPolicyRegion {
        region: super::super::correction_policy_region::CorrectionPolicyRegion,
    },
    CorrectionRegion {
        region: super::super::correction_region::CorrectionRegion,
    },
    CreateDraft {
        name: String,
        #[serde(default)]
        editor: EditorMetadata,
        #[serde(deserialize_with = "definition_json")]
        definition: NeutralDefinition,
    },
    ListDrafts {},
    GetDraft {
        id: String,
    },
    UpdateDraft {
        id: String,
        expected_revision: i64,
        name: String,
        #[serde(default)]
        editor: EditorMetadata,
        #[serde(deserialize_with = "definition_json")]
        definition: NeutralDefinition,
    },
    /// Omit save_digest to propose; repeat with the returned digest to save an inactive draft.
    Author {
        base: super::author::Base,
        #[serde(default)]
        edits: Vec<super::author::Edit>,
        target_operations: Option<Vec<super::super::catalog::DescriptorId>>,
        save_digest: Option<String>,
    },
    Validate {
        #[serde(deserialize_with = "definition_json")]
        definition: NeutralDefinition,
    },
    Preview {
        #[serde(deserialize_with = "definition_json")]
        definition: NeutralDefinition,
        inputs: std::collections::BTreeMap<String, Value>,
        subject: Option<std::collections::BTreeMap<String, Value>>,
    },
    Publish {
        id: String,
        expected_revision: i64,
    },
    GetPublication {
        id: String,
        revision: i64,
    },
    ClonePublication {
        id: String,
        revision: i64,
        name: String,
    },
    SaveOperation {
        expected_version: u32,
        descriptor: ActivityDescriptor,
    },
    /// Capture explicit UTF-8 text or a project-relative file as an immutable typed script.
    SaveScript {
        expected_version: u32,
        script: Box<super::scripts::ScriptAuthoring>,
    },
    /// Register an exact publication of this project as a reusable subflow activity.
    /// The backend reads the publication and pins its digest and interface.
    SaveSubflow {
        expected_version: u32,
        id: super::super::catalog::DescriptorId,
        publication: super::super::neutral_publication::PublicationRef,
    },
    SaveChildDispatch {
        /// Absent: the cohort is a run-time input of stories this run created.
        #[serde(default)]
        cohort: Option<super::super::run::native_cohort::Cohort>,
        expected_version: u32,
        id: super::super::catalog::DescriptorId,
        publication: super::super::neutral_publication::PublicationPin,
    },
    SavePreset {
        id: String,
        expected_revision: i64,
        instance: ActivityInstance,
    },
    GetPreset {
        id: String,
        revision: i64,
    },
    Start {
        request: super::super::run::neutral::NeutralStartRequest,
    },
    /// Reference is transport-only; it is not part of the durable start request.
    StartFactory {
        request: super::super::run::neutral::NeutralStartRequest,
        credential_reference: String,
    },
    /// Run the plan and story delivery workflow for one story; the same key
    /// resumes that run instead of starting another.
    StartDelivery {
        story: String,
        key: String,
    },
    DeliveryRuns {
        story: String,
    },
    /// The project's GitHub pull_request bindings that can review this pull
    /// request (its web URL) by hand.
    PrReviewTargets {
        pull_request: String,
    },
    /// Review one pull request (its web URL) with the publication of its
    /// pull_request binding. GitHub supplies the head and base now; the same
    /// head and base return the run that already reviews them.
    StartPrReview {
        pull_request: String,
        /// Required when several bindings review the repository.
        #[serde(default)]
        binding: Option<String>,
    },
    ListRuns {},
    ReleaseWorkspace {
        run_id: String,
    },
    Inspect {
        run_id: String,
        /// Absent: read from the first event.
        #[serde(default)]
        after_sequence: i64,
        /// Absent: the largest page the view accepts.
        #[serde(default = "default_event_page")]
        limit: usize,
    },
    Events {
        run_id: String,
        /// Absent: read from the first event.
        #[serde(default)]
        after_sequence: i64,
        /// Absent: the largest page the view accepts.
        #[serde(default = "default_event_page")]
        limit: usize,
    },
    Cancel {
        run_id: String,
        command_id: String,
        expected_sequence: i64,
    },
    OperatorAnswer {
        run_id: String,
        command_id: String,
        expected_sequence: i64,
        key: super::super::run::NeutralEffectKey,
        revision: u64,
        answer: super::super::run::native_operator::OperatorAnswer,
    },
    Answer {
        run_id: String,
        command_id: String,
        expected_sequence: i64,
        key: super::super::run::NeutralEffectKey,
        revision: u64,
        approved: bool,
    },
    /// Reconcile an uncertain mutation in an ended run. Keeps its original
    /// uncertainty and procedure; never resumes or repeats the mutation.
    ResolveMutation {
        run_id: String,
        command_id: String,
        expected_sequence: i64,
        key: super::super::run::NeutralEffectKey,
        /// Record how the retained reconciliation procedure was completed.
        evidence: String,
    },
}

// Internally tagged enums buffer maps through serde Content. JSON object keys
// must be decoded as JSON again for activity ordinals in input_bindings.
pub(super) fn definition_json<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<T, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map_err(serde::de::Error::custom)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NeutralDraft {
    pub id: String,
    pub project: String,
    pub name: String,
    pub revision: i64,
    pub latest_published_revision: i64,
    pub definition: NeutralDefinition,
    pub editor: EditorMetadata,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CatalogView {
    pub activities: Vec<ActivityDescriptor>,
    pub metanodes: Vec<PublicationView>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Diagnostic {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Validation {
    pub valid: bool,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub(crate) enum NeutralReply {
    CorrectionRegion(CorrectionRegionView),
    Schema(super::super::catalog::ObjectSchema),
    TriggerBindings(Vec<super::super::trigger::NeutralTriggerBinding>),
    Templates(Vec<super::templates::NeutralTemplate>),
    TriggerBinding(super::super::trigger::NeutralTriggerBinding),
    TriggerPreview(super::super::trigger::TriggerPreview),
    TriggerAdmission(Vec<super::super::trigger::TriggerAdmission>),
    Catalog(CatalogView),
    Draft(NeutralDraft),
    Drafts(Vec<NeutralDraft>),
    Validation(Validation),
    Authored(Value),
    Preview(Value),
    Publication(PublicationView),
    Operation(ActivityDescriptor),
    Preset(super::super::activity_preset::ActivityPreset),
    Inspection(Value),
    WorkspaceRelease(Value),
    Events(Value),
    DeliveryRuns(Vec<Value>),
    PrReviewTargets(Vec<super::super::run::neutral_pr_review::PrReviewTarget>),
    Runs(Vec<Value>),
}

/// Designer renders this boundary; publishing still uses the normal draft API.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CorrectionRegionView {
    pub region: super::super::correction_region::CorrectionRegion,
    pub definition: NeutralDefinition,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorMetadata {
    #[serde(default)]
    pub labels: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub presets: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct PublicationView {
    #[serde(flatten)]
    pub publication: NeutralPublication,
    pub editor: EditorMetadata,
}

/// The largest event page a run view accepts (`run/neutral_views.rs`).
pub(crate) const MAX_EVENT_PAGE: usize = 500;

fn default_event_page() -> usize {
    MAX_EVENT_PAGE
}

#[cfg(test)]
mod cursor_default_tests {
    use super::NeutralAction;

    // Catches: a caller that omits the cursor gets a 422 instead of the first page.
    #[test]
    fn inspect_and_events_default_to_the_first_full_page() {
        for action in ["inspect", "events"] {
            let parsed: NeutralAction =
                serde_json::from_value(serde_json::json!({"action": action, "run_id": "r"}))
                    .unwrap();
            let (after, limit) = match parsed {
                NeutralAction::Inspect {
                    after_sequence,
                    limit,
                    ..
                }
                | NeutralAction::Events {
                    after_sequence,
                    limit,
                    ..
                } => (after_sequence, limit),
                other => panic!("{other:?}"),
            };
            assert_eq!((after, limit), (0, 500), "{action}");
        }
    }
}
