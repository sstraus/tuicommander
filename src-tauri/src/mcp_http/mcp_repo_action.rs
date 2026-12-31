//! Typed native repo action input.
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};

fn decode_progress_input<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Result<crate::progress::ProgressListInput, String>>, D::Error> {
    let input = Option::<serde_json::Map<String, serde_json::Value>>::deserialize(deserializer)?;
    Ok(input.map(|input| {
        serde_json::from_value(serde_json::Value::Object(input))
            .map_err(|error| format!("progress_invalid_request: {error}"))
    }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum RepoAction {
    List {},
    Add {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    Active {},
    Status {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: Option<String>,
    },
    /// Open GitHub issues in this registered project (same read as the Issues view).
    GithubIssues {
        path: String,
    },
    /// Open GitHub pull requests with head and review/check status.
    PullRequests {
        path: String,
    },
    /// Current GitHub pull request metadata, including a closed or merged request.
    PullRequest {
        path: String,
        number: i64,
    },
    /// Published review bodies and their commit_id; follow next_page until null.
    PullRequestReviews {
        path: String,
        number: i64,
        /// Read one published review by id, otherwise a page of reviews.
        review_id: Option<u64>,
        /// One-based page, default 1; each page contains at most 100 reviews.
        page: Option<u32>,
    },
    /// Resolve a local branch/ref to its exact commit and subject; optional patch.
    Commit {
        path: String,
        git_ref: String,
        include_diff: Option<bool>,
    },
    BranchIntegrations {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    BranchIntegration {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
        /// Local branch name (required for worktree_lifecycle, worktree_remove and branch_delete; for worktree_create, a descriptive name for the task, e.g. fix/<topic>; random if omitted)
        branch: String,
    },
    SafeWorktrees {
        /// Absolute repository path
        path: String,
    },
    WorktreeList {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    WorktreeLifecycle {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
        /// Local branch name (required for worktree_lifecycle, worktree_remove and branch_delete; for worktree_create, a descriptive name for the task, e.g. fix/<topic>; random if omitted)
        branch: String,
    },
    WorktreeCreate {
        /// Local branch name (required for worktree_lifecycle, worktree_remove and branch_delete; for worktree_create, a descriptive name for the task, e.g. fix/<topic>; random if omitted)
        branch: Option<String>,
        /// Base ref to branch from, default HEAD (action=worktree_create)
        base_ref: Option<String>,
        /// Auto-create a PTY session in the worktree (action=worktree_create, default false)
        spawn_session: Option<bool>,
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    #[schemars(extend("anyOf" = [{"required":["branch"]},{"required":["worktree_path"]}]))]
    WorktreeRemove {
        /// Local branch name (required for worktree_lifecycle, worktree_remove and branch_delete; for worktree_create, a descriptive name for the task, e.g. fix/<topic>; random if omitted)
        branch: Option<String>,
        /// action=worktree_remove: absolute path of a detached (orphan) checkout, instead of branch; action=archived_remove: the one archived checkout to remove
        worktree_path: Option<String>,
        /// action=worktree_remove optional, default false. Explicitly permits discarding dirty workspace state; obtain user confirmation before setting it.
        force: Option<bool>,
        /// action=worktree_remove optional. Defaults to true unless force is true; an explicit true still requires branch safety proof.
        delete_branch: Option<bool>,
        /// action=worktree_remove optional, default false. Override a locked worktree only after explicit user confirmation.
        override_lock: Option<bool>,
        /// action=worktree_remove: lifecycle fingerprint shown at force confirmation. Removal refuses if the worktree changed.
        expected_fingerprint: Option<String>,
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    ArchivedList {
        worktree_path: Option<String>,
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    ArchivedRemove {
        /// action=worktree_remove: absolute path of a detached (orphan) checkout, instead of branch; action=archived_remove: the one archived checkout to remove
        worktree_path: Option<String>,
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    OrphanCleanupAnswer {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
        /// action=orphan_cleanup_answer: remove or keep the pending orphan cleanup for path
        decision: String,
    },
    BranchDelete {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
        /// Local branch name (required for worktree_lifecycle, worktree_remove and branch_delete; for worktree_create, a descriptive name for the task, e.g. fix/<topic>; random if omitted)
        branch: String,
    },
    ProgressList {
        /// Typed action payload for progress_list. Defaults to 8 entries; follow nextCursor until null. Unknown fields are rejected.
        #[schemars(extend("properties" = {"progressOnly":{"type":"boolean","description":"Only intent, done and blocked entries, applied before paging. Defaults to false."},"blockedOnly":{"type":"boolean","description":"Only blocked entries, applied before paging."},"ptyId":{"type":"string","description":"Only this terminal's entries, applied before paging."},"limit":{"type":"integer","minimum":0,"description":"Entries per page, default 8; clamped to 1..100."},"cursor":{"type":"integer","description":"The previous page's nextCursor; omit for the newest page."}}, "additionalProperties" = false))]
        #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
        #[serde(default, deserialize_with = "decode_progress_input")]
        input: Option<Result<crate::progress::ProgressListInput, String>>,
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    GetSettings {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
    },
    SetSettings {
        /// Absolute path to git repository (required for worktree_list, worktree_lifecycle, worktree_create, worktree_remove, branch_delete, progress_list, get_settings, set_settings; optional filter for status)
        path: String,
        /// action=set_settings: repository setting keys to change, e.g. {"after_merge":"delete"}; null restores the inherited default
        settings: serde_json::Map<String, serde_json::Value>,
    },
    WorkItem(WorkItemRead),
    WorkItemAct(WorkItemWrite),
    Help {},
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct WorkItemRead {
    /// WorkItemRef for work_item/work_item_act
    #[schemars(extend("properties" = {"providerId":{"type":"string"},"accountId":{"type":"string"},"id":{"type":"string"}}, "required" = ["providerId","accountId","id"], "additionalProperties" = false))]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub(super) reference: Option<crate::work_items::model::WorkItemRef>,
    /// Work-item URL resolved by the loaded plugin
    pub(super) url: Option<String>,
    /// Exact provider key; requires provider_id and account_id
    pub(super) key: Option<String>,
    /// Provider owning key
    pub(super) provider_id: Option<String>,
    /// Account owning key
    pub(super) account_id: Option<String>,
    /// Next comment cursor returned inside the content block
    pub(super) cursor: Option<String>,
    /// Comment page size (default 50)
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "Option<u64>")]
    pub(super) limit: Option<u32>,
    #[schemars(skip)]
    pub(super) operation: Option<crate::work_items::protocol::WorkItemAction>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct WorkItemWrite {
    /// WorkItemRef for work_item/work_item_act
    #[schemars(extend("properties" = {"providerId":{"type":"string"},"accountId":{"type":"string"},"id":{"type":"string"}}, "required" = ["providerId","accountId","id"], "additionalProperties" = false))]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub(super) reference: Option<crate::work_items::model::WorkItemRef>,
    /// Work-item URL resolved by the loaded plugin
    pub(super) url: Option<String>,
    /// Exact provider key; requires provider_id and account_id
    pub(super) key: Option<String>,
    /// Provider owning key
    pub(super) provider_id: Option<String>,
    /// Account owning key
    pub(super) account_id: Option<String>,
    /// Opt-in work_item_act operation
    #[schemars(extend("properties" = {"kind":{"type":"string","enum":["comment","transition"]},"value":{"type":"string"}}, "required" = ["kind","value"], "additionalProperties" = false))]
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub(super) operation: crate::work_items::protocol::WorkItemAction,
    // Legacy writes accept read paging fields but never use them.
    #[serde(rename = "cursor")]
    #[schemars(skip)]
    _cursor: Option<String>,
    #[serde(rename = "limit")]
    #[schemars(skip)]
    _limit: Option<u32>,
}
