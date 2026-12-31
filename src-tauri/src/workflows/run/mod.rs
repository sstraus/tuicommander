pub(crate) mod bot_permission;
mod bot_views;
pub(super) mod check;
#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod correction_action_tests;
#[cfg(test)]
mod correction_driver;
#[cfg(test)]
mod correction_fixture;
mod correction_generation;
#[cfg(test)]
mod correction_generation_tests;
mod correction_native;
#[cfg(test)]
mod correction_native_fixture;
mod correction_native_output;
#[cfg(test)]
mod correction_native_tests;
mod correction_policy;
#[cfg(test)]
mod correction_region_tests;
pub mod evidence;

pub(crate) mod neutral;
pub(crate) mod neutral_api;
mod neutral_native;
mod neutral_summaries;
mod neutral_views;
#[cfg(test)]
mod neutral_views_tests;
pub(crate) use neutral_effects::EffectKey as NeutralEffectKey;
pub(crate) use neutral_runtime::NeutralHost;
mod criterion_coverage;
mod delivery_checkout;
mod delivery_merge;
mod delivery_publish;
pub(crate) mod factory_credentials;
mod native_agent;
#[cfg(test)]
mod native_agent_test_support;
mod native_approval;
mod native_batch;
mod native_batch_evidence;
pub(crate) mod native_cohort;
#[cfg(test)]
mod native_cohort_test_support;
#[cfg(test)]
mod native_cohort_tests;
mod native_config;
mod native_connectors;
mod native_dispatch;
#[cfg(test)]
mod native_family_tests;
mod native_fanout;
mod native_git;
#[cfg(test)]
mod native_git_tests;
mod native_github;
mod native_github_git;
#[cfg(test)]
mod native_github_tests;
mod native_host;
#[cfg(test)]
mod native_http_dispatch_tests;
#[cfg(test)]
mod native_issue_child_tests;
mod native_issue_effect;
#[cfg(test)]
mod native_issue_effect_tests;
mod native_issue_graph;
#[cfg(test)]
mod native_issue_graph_tests;
mod native_issue_handoff;
mod native_issue_mediated;
mod native_issue_policy;
mod native_issue_prepare;
#[cfg(test)]
mod native_issue_prepare_tests;
mod native_issue_publication;
#[cfg(test)]
mod native_issue_publication_tests;
mod native_issue_read;
mod native_issue_service;
mod native_issue_source;
#[cfg(test)]
mod native_issue_tests;
mod native_issue_triage;
#[cfg(test)]
mod native_issue_triage_tests;
mod native_model;
mod native_operations;
pub(crate) mod native_operator;
mod native_operator_actions;
#[cfg(test)]
mod native_operator_tests;
mod native_publication_recovery;
#[cfg(test)]
mod native_receipt_tests;
mod native_review;
mod native_review_policy;
mod native_role_context;
#[cfg(test)]
mod native_role_context_tests;
mod native_runtime;
mod native_stage;
mod native_worker;
pub(crate) use native_review::{ReviewReceipt, observed_review};
#[cfg(test)]
mod native_review_tests;
mod native_story;
mod native_story_create;
#[cfg(test)]
mod native_story_tests;
#[cfg(test)]
mod native_test_support;
#[cfg(test)]
mod native_tests;
pub(crate) use native_operations::{NativeCaller, NativeContext};

mod neutral_adapter_retry;
mod neutral_agent;
#[cfg(test)]
mod neutral_agent_adapter;
#[cfg(test)]
mod neutral_agent_tests;
#[cfg(test)]
mod neutral_effect_tests;
pub(crate) mod neutral_effects;
mod neutral_escalation;
mod neutral_execution;
pub(crate) use neutral_execution::NeutralStatus;
#[cfg(test)]
mod neutral_execution_tests;
mod neutral_github_admission;
#[cfg(test)]
mod neutral_github_intake_tests;
#[cfg(test)]
mod neutral_github_outbox_tests;
#[cfg(test)]
mod neutral_github_poll_tests;
pub(crate) mod neutral_github_review;
#[cfg(test)]
mod neutral_github_review_tests;
mod neutral_github_source;
#[cfg(test)]
mod neutral_github_tests;
mod neutral_gitlab;
mod neutral_gitlab_client;
#[cfg(test)]
mod neutral_gitlab_fixture;
#[cfg(test)]
mod neutral_gitlab_intake_tests;
#[cfg(test)]
mod neutral_gitlab_read_tests;
#[cfg(test)]
mod neutral_gitlab_tests;
mod neutral_mail;
pub(crate) mod neutral_pr_review;
#[cfg(test)]
mod neutral_pr_review_tests;
mod neutral_pr_self_events;

mod neutral_telegram;
mod neutral_telegram_callbacks;
mod neutral_telegram_contract;
#[cfg(test)]
mod neutral_telegram_test_fixture;
#[cfg(test)]
mod neutral_telegram_tests;
pub(crate) use neutral_telegram_contract::{TelegramOperation, TelegramRequest};
mod neutral_http;
pub(crate) use neutral_http::HttpConnector;
#[cfg(test)]
mod neutral_http_boundary_tests;
mod neutral_http_client;
#[cfg(test)]
mod neutral_http_fixture;
#[cfg(test)]
mod neutral_http_fixture_server;
#[cfg(test)]
mod neutral_http_tests;
#[cfg(test)]
mod neutral_issue_template_live;
#[cfg(test)]
mod neutral_issue_template_tests;
pub(crate) mod neutral_jira;
mod neutral_jira_client;
#[cfg(test)]
mod neutral_jira_comment_tests;
#[cfg(test)]
mod neutral_jira_fixture;
#[cfg(test)]
mod neutral_jira_mutation_tests;
#[cfg(test)]
mod neutral_jira_observation_tests;
mod neutral_jira_operation;
mod neutral_jira_reconcile;
#[cfg(test)]
mod neutral_jira_recovery_tests;
#[cfg(test)]
mod neutral_jira_tests;
#[cfg(test)]
mod neutral_kernel_liveness_tests;
mod neutral_model_adapter;
#[cfg(test)]
mod neutral_model_adapter_tests;
mod neutral_model_dispatch;
mod neutral_model_mcp;
mod neutral_model_recovery;
mod neutral_model_request;
mod neutral_model_tools;
mod neutral_recovery;
mod neutral_runtime;
#[cfg(test)]
mod neutral_runtime_tests;
#[cfg(test)]
mod neutral_scope_tests;
mod neutral_scopes;
pub(super) mod neutral_script;
#[cfg(test)]
mod neutral_tests;
#[cfg(test)]
mod neutral_trigger_baseline_tests;
#[cfg(test)]
mod neutral_trigger_coalescing_tests;
#[cfg(test)]
mod neutral_trigger_fixture;
#[cfg(test)]
mod trigger_recovery_tests;
#[cfg(test)]
pub(crate) use neutral_trigger_fixture::install_github_issue_binding;
#[cfg(test)]
mod live_delivery_tests;
#[cfg(test)]
mod live_support;
#[cfg(test)]
mod neutral_trigger_isolation_tests;
mod neutral_trigger_start;
mod neutral_trigger_store;
#[cfg(test)]
mod neutral_trigger_tests;
mod neutral_triggers;
pub(crate) mod plan_delivery;
#[cfg(test)]
mod plan_delivery_tests;
#[cfg(test)]
mod pr_review_check_wait_tests;
#[cfg(test)]
mod pr_review_workflow_tests;
mod runtime;
mod store;

pub(crate) use check::shutdown_checks;
pub(crate) use runtime::{ExecutorHealth, WorkflowRuntime};
pub use store::*;
mod api;

#[cfg(test)]
mod native_review_policy_tests;

mod native_role_budget;

mod native_policy_checks;

#[cfg(test)]
mod native_binding_tests;

#[cfg(test)]
mod native_approval_tests;
#[cfg(test)]
mod native_grant_tests;
#[cfg(test)]
pub(crate) use native_grant_tests::{NeutralRepair, unanswered_repair};
#[cfg(test)]
mod native_role_recovery_tests;
