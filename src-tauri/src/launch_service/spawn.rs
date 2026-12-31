//! Process creation shared by managed application launches and transport adapters.
use crate::launch_service::identity::{
    INITIAL_PROMPT_DELIVERY_TIMEOUT, is_pending_parent, now_unix_ms, pending_parent_id,
    task_owner_identity,
};
use crate::progress::journal_hand_off;
use crate::pty::spawn_reader_thread;
use crate::{AppState, MAX_CONCURRENT_SESSIONS, PtySession};
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, PtySize};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(feature = "desktop")]
use tauri::Emitter;
use uuid::Uuid;

/// First line of the prompt of a managed child.
pub(crate) const MANAGED_BRIEF_OPEN: &str = "## TUICommander Multi-Agent Context";

/// Build the full prompt for a spawned agent.
/// Prepends multi-agent context when the caller is a registered peer so the child
/// knows its identity and how to communicate back, then the parent repository's
/// child contract when it has one. Returns the original prompt unchanged when
/// called outside a multi-agent context (`parent_tuic` is `None`). An empty
/// task stays empty: identity registration must not start model work by itself.
pub(crate) fn build_spawn_prompt(
    prompt: &str,
    parent_tuic: Option<&str>,
    session_id: &str,
    peer_name: &str,
    contract: Option<&str>,
) -> String {
    if prompt.is_empty() {
        return String::new();
    }
    let Some(parent) = parent_tuic else {
        return prompt.to_string();
    };
    let contract = contract
        .map(|text| format!("## Child Contract\n\n{}\n\n", text.trim_end()))
        .unwrap_or_default();
    format!(
        "{MANAGED_BRIEF_OPEN}\n\
         You are operating as a managed peer. There is no separate swarm action; use the agent and session primitives.\n\
         - You are pre-registered as peer `{peer_name}`.\n\
         - Your session ID (`$TUIC_SESSION`): `{session_id}`\n\
         - Your parent agent session: `{parent}`\n\n\
         TUICommander already created your peer identity and inbox. If an MCP\n\
         reconnect reports that you are unregistered, repair the binding with:\n\
         `agent action=register tuic_session=\"{session_id}\" name=\"{peer_name}\"`\n\n\
         You can communicate with your parent at any time, and must report task\n\
         completion or a real blocker with:\n\
         `agent action=send to=\"{parent}\" message=\"<done summary>\"`\n\
         Always use the TUICommander `agent` tool for this. The client's built-in SendMessage and\n\
         ListAgents reach only that client's own subagents; they answer \"No agent named ... is reachable\"\n\
         and the report is lost. Check that the reply has `delivered` true or a `message_id`.\n\n\
         A script you start can call you back with its data when it ends: its last step\n\
         `{callback}`\n\
         puts that data in your inbox as mail (the recipient may be any peer id, name or terminal alias).\n\n\
         {contract}\
         ## Your Task\n\n\
         {prompt}",
        callback = script_callback_command(session_id, cfg!(unix)),
    )
}

/// Repository file that holds the contract a parent gives every managed child.
pub(crate) const CHILD_CONTRACT_FILE: &str = ".tuic-child-contract.md";

/// The parent's child contract with its `{{token}}` values filled, or `None` when
/// the parent's working directory has no contract file. The host that launches
/// the child does not matter: an ego, Codex or Claude parent in the same
/// repository gives the same contract, however short its own brief is.
fn child_contract(
    state: &AppState,
    parent: &str,
    managed_parent_cwd: Option<&str>,
    values: &[(&str, Option<&str>)],
) -> Result<Option<String>, String> {
    let parent_cwd = state
        .live_pty_for_peer(parent)
        .and_then(|pty| {
            state
                .session_maps
                .sessions
                .get(&pty)
                .and_then(|session| session.lock().cwd.clone())
        })
        .or_else(|| managed_parent_cwd.map(str::to_string))
        .or_else(|| {
            state
                .acp
                .peer_root(parent)
                .map(|root| root.to_string_lossy().into_owned())
        });
    let Some(parent_cwd) = parent_cwd else {
        return Ok(None);
    };
    let Some(template) = crate::repo_template::read(&parent_cwd, CHILD_CONTRACT_FILE)? else {
        return Ok(None);
    };
    Ok(Some(crate::repo_template::substitute(&template, |token| {
        values
            .iter()
            .find(|(name, _)| *name == token)
            .map(|(_, value)| value.unwrap_or_default().to_string())
    })))
}

/// The command a script runs to mail its result to `recipient`. Unix reaches the
/// inbound webhook over `$TUIC_SOCKET`; `--fail-with-body` makes a refused
/// request (unknown recipient, oversized body) exit non-zero. Windows has no
/// such socket and its TCP listener runs only with remote access, so it uses the
/// `tuic` CLI over the named pipe, the same send path.
pub(crate) fn script_callback_command(recipient: &str, unix: bool) -> String {
    if unix {
        format!(
            "curl -sS --fail-with-body --unix-socket \"$TUIC_SOCKET\" --data-binary @<result file> http://localhost/agent/webhook/{recipient}"
        )
    } else {
        format!("tuic agent send {recipient} \"<result text>\"")
    }
}

pub(crate) fn resolve_effective_spawn_cwd(
    state: &AppState,
    explicit_cwd: Option<&str>,
    managed_parent_cwd: Option<&str>,
    caller_tuic: Option<&str>,
    mcp_session_id: Option<&str>,
) -> Option<String> {
    explicit_cwd
        .map(str::to_string)
        .or_else(|| {
            caller_tuic.and_then(|parent| {
                state.live_pty_for_peer(parent).and_then(|pty| {
                    state
                        .session_maps
                        .sessions
                        .get(&pty)
                        .and_then(|session| session.lock().cwd.clone())
                })
            })
        })
        // The bridge header identifies the actual managed PTY when no verified
        // caller binding exists. A conflicting bound caller rejects this hint
        // before resolution reaches this function.
        .or_else(|| managed_parent_cwd.map(str::to_string))
        // Non-managed clients have no PTY header; initialize roots remain the
        // final repo-scoped fallback.
        .or_else(|| {
            mcp_session_id.and_then(|sid| {
                state
                    .mcp
                    .sessions
                    .get(sid)
                    .and_then(|meta| meta.repo_path.clone())
            })
        })
}

/// A resolved saved run configuration and its agent defaults.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedRunConfig {
    /// The canonical agent type key (e.g. "claude", "codex").
    pub(crate) agent_type: String,
    /// The matched run config, if any.
    name: Option<String>,
    /// Override command from the matched run config, if any.
    pub(crate) command: Option<String>,
    /// Override args from the matched run config, if any.
    pub(crate) args: Option<Vec<String>>,
    pub(crate) model: Option<String>,
    /// Env vars from the matched run config, if any.
    pub(crate) env: std::collections::HashMap<String, String>,
    /// Literal Codex selects its default, preserving interactive task delivery.
    default_config: bool,
}

/// Resolve an `agent_type` parameter as either:
/// 1. A run config name (case-insensitive match across all enabled agents), or
/// 2. A literal agent type / binary name.
///
/// Returns `ResolvedRunConfig` with overrides when a run config matches,
/// or just the agent_type passthrough when it doesn't.
pub(crate) fn resolve_run_config(
    agent_type: &str,
    agents_cfg: &crate::config::AgentsConfig,
) -> ResolvedRunConfig {
    let needle = agent_type.to_ascii_lowercase();

    // The automation boundary and interactive spawn share saved-profile identity.
    if let Some((agent_key, cfg)) = agents_cfg.named_run_config(agent_type) {
        return ResolvedRunConfig {
            agent_type: agent_key.to_owned(),
            name: Some(cfg.name.clone()),
            command: Some(cfg.command.clone()),
            args: Some(cfg.args.clone()),
            model: cfg.model.clone(),
            env: cfg.env.clone(),
            default_config: false,
        };
    }

    // Literal Codex consumes the same visible default used by terminal menus.
    if needle == "codex"
        && let Some(settings) = agents_cfg.agents.get("codex")
        && let Some(cfg) = settings
            .run_configs
            .iter()
            .find(|cfg| cfg.is_default)
            .or_else(|| settings.run_configs.first())
    {
        return ResolvedRunConfig {
            agent_type: "codex".into(),
            name: Some(cfg.name.clone()),
            command: Some(cfg.command.clone()),
            args: Some(cfg.args.clone()),
            model: cfg.model.clone(),
            env: cfg.env.clone(),
            default_config: true,
        };
    }

    // Pass 2: treat other literal agent types as before (no run config overrides)
    ResolvedRunConfig {
        agent_type: agent_type.to_string(),
        name: None,
        command: None,
        args: None,
        model: None,
        env: Default::default(),
        default_config: false,
    }
}

/// Substitute `{prompt}` placeholders in args, or append the prompt at the end, behind
/// the option that the agent needs for it (agy exits on a bare prompt).
pub(crate) fn substitute_prompt_in_args(
    agent_type: &str,
    args: &[String],
    prompt: &str,
) -> Vec<String> {
    let has_placeholder = args.iter().any(|a| a.contains("{prompt}"));
    if has_placeholder {
        args.iter().map(|a| a.replace("{prompt}", prompt)).collect()
    } else {
        let mut result: Vec<String> = args.to_vec();
        if !prompt.is_empty() {
            result.extend(crate::agent::prompt_option(agent_type, args));
            result.push(prompt.to_string());
        }
        result
    }
}

/// Finalize caller-supplied argv without silently dropping the required task.
/// A `{prompt}` placeholder is an explicit delivery decision and is preserved
/// verbatim after substitution. Flags-only argv inherits the built-in behavior:
/// prefill-only agents receive the task through deferred PTY injection; other
/// agents receive it as the final argument.
pub(crate) fn finalize_explicit_spawn_args(
    agent_type: &str,
    explicit: &[String],
    prompt: &str,
) -> (Vec<String>, Option<String>) {
    if explicit.iter().any(|arg| arg.contains("{prompt}")) {
        return (
            substitute_prompt_in_args(agent_type, explicit, prompt),
            None,
        );
    }
    // Value-taking root options from installed `codex --help` (2026-10-04).
    // Attached values (`--profile=review`, `-preview`) stay in the option token.
    const CODEX_VALUE_OPTIONS: &[&str] = &[
        "-c",
        "--config",
        "--enable",
        "--disable",
        "--remote",
        "--remote-auth-token-env",
        "-i",
        "--image",
        "-m",
        "--model",
        "--local-provider",
        "-p",
        "--profile",
        "-s",
        "--sandbox",
        "-C",
        "--cd",
        "--add-dir",
        "-a",
        "--ask-for-approval",
    ];
    let mut codex_subcommand = false;
    if agent_type == "codex" {
        let mut args = explicit.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                break;
            }
            if CODEX_VALUE_OPTIONS.contains(&arg.as_str()) {
                args.next();
            } else if !arg.starts_with('-') {
                codex_subcommand = matches!(arg.as_str(), "exec" | "e" | "review");
                break;
            }
        }
    }
    if crate::agent::prompt_prefill_only(agent_type)
        && !(agent_type == "codex"
            && (explicit.first().is_some_and(|arg| !arg.starts_with('-')) || codex_subcommand))
    {
        return (explicit.to_vec(), Some(prompt.to_string()));
    }
    (
        substitute_prompt_in_args(agent_type, explicit, prompt),
        None,
    )
}

/// Final argv + optional deferred initial prompt for an orchestrated agent spawn.
///
/// For prefill-only TUIs (`crate::agent::prompt_prefill_only`, e.g. codex) the
/// task must NOT ride in argv — it prefills the interactive input without
/// submitting, parking the child forever (story 091). Every argv element
/// carrying `{prompt}` is dropped and the prompt is returned separately for the
/// caller to queue as a pending injection, delivered (text + CR) on the child's
/// first idle. All other agents keep the normal placeholder substitution.
///
/// Applied ONLY to the built-in `default_prompt_args` template path — a
/// user-authored run config (e.g. codex `["exec", "{prompt}"]`) is authoritative
/// and must never be rewritten behind the user's back.
pub(crate) fn finalize_spawn_args(
    agent_type: &str,
    merged: &[String],
    prompt: &str,
) -> (Vec<String>, Option<String>) {
    if crate::agent::prompt_prefill_only(agent_type) {
        let argv = merged
            .iter()
            .filter(|a| !a.contains("{prompt}"))
            .cloned()
            .collect();
        (argv, Some(prompt.to_string()))
    } else {
        (substitute_prompt_in_args(agent_type, merged, prompt), None)
    }
}

/// Merge MCP params (model, print_mode, output_format) into run config args.
/// Returns Ok(merged args) or Err(conflict description).
///
/// `agent_type` gates the Claude-only flags: `--print` and `--output-format` are
/// understood only by the `claude` CLI. For any other agent (codex, agy,
/// goose, …) they are DROPPED with a `warn` — injecting them makes the child
/// clap-exit 2 and the spawn silently fails. `--model` is generic
/// and passed through for every agent.
///
/// Placement: when `default_template` is true (args came from
/// `default_prompt_args`, not a user run config) claude's flags go FIRST, in
/// `--print`, `--output-format`, `--model` order — byte-identical to the retired
/// dedicated claude spawn branch, whose argv put every flag before the
/// positional prompt (story 092). Everything else — every other agent AND every
/// user-authored run config (whose args may start with a wrapper subcommand
/// flags must not precede) — keeps flags appended, as before.
use crate::config::CODEX_BYPASS_ARG;

pub(crate) fn is_direct_codex_executable(binary_path: &str) -> bool {
    is_direct_executable(binary_path, "codex")
}

fn is_direct_executable(binary_path: &str, agent_binary: &str) -> bool {
    let file_name = binary_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(binary_path);
    std::path::Path::new(file_name)
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(agent_binary))
}

pub(crate) fn resolve_spawn_agent_type(
    binary_path: &str,
    configured: Option<&str>,
) -> Option<String> {
    if is_direct_codex_executable(binary_path) {
        Some("codex".to_string())
    } else {
        configured.map(str::to_string)
    }
}

/// Keep Claude's harness-owned background output under Gits unless the user
/// supplied a location through inherited, run-config or caller environment.
pub(crate) fn apply_managed_claude_tmpdir(
    cmd: &mut CommandBuilder,
    agent_type: Option<&str>,
) -> Result<(), String> {
    if agent_type != Some("claude") || cmd.get_env("CLAUDE_CODE_TMPDIR").is_some() {
        return Ok(());
    }
    let home = cmd
        .get_env("HOME")
        .map(std::path::PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or("Cannot determine home directory for Claude background output")?;
    let temp_root = home.join("Gits/.tmp");
    if !temp_root.is_dir() {
        return Ok(());
    }
    let path = temp_root.join("claude");
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("Cannot create Claude background output directory: {error}"))?;
    cmd.env("CLAUDE_CODE_TMPDIR", path.as_os_str());
    Ok(())
}

fn codex_wrapper_launch_warning(
    effective_agent_type: Option<&str>,
    binary_path: &str,
) -> Option<String> {
    (effective_agent_type == Some("codex") && !is_direct_codex_executable(binary_path)).then(|| {
        format!(
            "Codex run config command '{}' is a wrapper; TUIC did not inject {CODEX_BYPASS_ARG} and cannot validate whether the wrapper enables it internally.",
            binary_path
        )
    })
}

#[derive(Clone, Copy)]
pub(crate) enum SpawnPromptDelivery {
    Explicit,
    RunConfig,
    /// A run config whose command is the user's own program. Its prompt stays
    /// positional: the options of the agent are unknown to that program.
    WrapperRunConfig,
    DefaultTemplate,
    BarePrompt,
    Literal,
    ManualPrompt,
}

pub(crate) struct McpSpawnArgs<'a> {
    pub(crate) agent_type: &'a str,
    pub(crate) args: &'a [String],
    pub(crate) prompt: &'a str,
    pub(crate) model: Option<&'a str>,
    pub(crate) print_mode: bool,
    pub(crate) output_format: Option<&'a str>,
    pub(crate) delivery: SpawnPromptDelivery,
}

pub(crate) fn compose_mcp_spawn_args(
    spawn: McpSpawnArgs<'_>,
) -> Result<(Vec<String>, Option<String>), String> {
    if matches!(spawn.delivery, SpawnPromptDelivery::Literal) {
        return Ok((spawn.args.to_vec(), None));
    }
    if matches!(
        spawn.delivery,
        SpawnPromptDelivery::BarePrompt | SpawnPromptDelivery::ManualPrompt
    ) {
        let mut args = Vec::new();
        if spawn.print_mode {
            args.push("--print".to_string());
        }
        if let Some(format) = spawn.output_format {
            args.push("--output-format".to_string());
            args.push(format.to_string());
        }
        if let Some(model) = spawn.model {
            args.push("--model".to_string());
            args.push(model.to_string());
        }
        if !spawn.prompt.is_empty() || matches!(spawn.delivery, SpawnPromptDelivery::ManualPrompt) {
            args.push(spawn.prompt.to_string());
        }
        return Ok((args, None));
    }
    let default_template = matches!(spawn.delivery, SpawnPromptDelivery::DefaultTemplate);
    // Built-in templates contain task-specific subcommands/flags as well as
    // the placeholder. An empty launch uses only its ordinary launch options.
    let args = if spawn.prompt.is_empty() && default_template {
        &[]
    } else {
        spawn.args
    };
    let merged = merge_mcp_params_into_args(
        spawn.agent_type,
        args,
        spawn.model,
        spawn.print_mode,
        spawn.output_format,
        default_template,
    )?;
    if matches!(spawn.delivery, SpawnPromptDelivery::WrapperRunConfig) {
        return Ok((substitute_prompt_in_args("", &merged, spawn.prompt), None));
    }
    if spawn.prompt.is_empty() || matches!(spawn.delivery, SpawnPromptDelivery::RunConfig) {
        return Ok((
            substitute_prompt_in_args(spawn.agent_type, &merged, spawn.prompt),
            None,
        ));
    }
    if default_template {
        Ok(finalize_spawn_args(spawn.agent_type, &merged, spawn.prompt))
    } else {
        Ok(finalize_explicit_spawn_args(
            spawn.agent_type,
            &merged,
            spawn.prompt,
        ))
    }
}

pub(crate) fn merge_mcp_params_into_args(
    agent_type: &str,
    args: &[String],
    model: Option<&str>,
    print_mode: bool,
    output_format: Option<&str>,
    default_template: bool,
) -> Result<Vec<String>, String> {
    let is_claude = agent_type == "claude";
    let base_args = args.to_vec();
    let mut flags: Vec<String> = Vec::new();

    if print_mode {
        if !is_claude {
            tracing::warn!(
                agent_type,
                "Dropping Claude-only MCP param print_mode (--print) for non-claude agent"
            );
        } else if !base_args.iter().any(|a| a.starts_with("--print")) {
            flags.push("--print".to_string());
        }
    }

    if let Some(fmt) = output_format {
        if !is_claude {
            tracing::warn!(
                agent_type,
                output_format = fmt,
                "Dropping Claude-only MCP param output_format (--output-format) for non-claude agent"
            );
        } else if base_args.iter().any(|a| a.starts_with("--output-format")) {
            return Err(format!(
                "Conflict: run config already contains --output-format but MCP param output_format=\"{}\" was also passed",
                fmt
            ));
        } else {
            flags.push("--output-format".to_string());
            flags.push(fmt.to_string());
        }
    }

    if let Some(model_val) = model {
        if base_args.iter().any(|a| a.starts_with("--model")) {
            return Err(format!(
                "Conflict: run config already contains --model but MCP param model=\"{}\" was also passed",
                model_val
            ));
        }
        flags.push("--model".to_string());
        flags.push(model_val.to_string());
    }

    let merged = if is_claude && default_template {
        let mut m = flags;
        m.extend(base_args);
        m
    } else {
        let mut m = base_args;
        m.extend(flags);
        m
    };
    Ok(merged)
}

/// Assigned by trusted adapters, never deserialized from request JSON.
#[derive(Clone, Debug)]
pub(crate) enum SpawnOrigin {
    Managed,
    OwnerHttp,
}

impl SpawnOrigin {
    fn is_managed(&self) -> bool {
        matches!(self, Self::Managed)
    }
}

/// A validated launch description, independent of the calling transport.
#[derive(Clone, Debug)]
pub(crate) struct SpawnRequest {
    pub(crate) origin: SpawnOrigin,
    pub(crate) handoff: crate::bots::handoff::Handoff,
    pub prompt: String,
    pub keep_open: bool,
    pub env: std::collections::HashMap<String, String>,
    pub pty_description: Option<String>,
    pub binary_path: Option<String>,
    pub agent_type: Option<String>,
    pub rows: u16,
    pub cols: u16,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub args: Option<Vec<String>>,
    pub model: Option<String>,
    pub print_mode: bool,
    pub output_format: Option<String>,
    pub scope: Option<String>,
    pub capabilities: Option<crate::agent_capabilities::CapabilitySet>,
}

impl SpawnRequest {
    pub(crate) fn new(origin: SpawnOrigin, prompt: String) -> Self {
        let pty_description = super::description::resolve_spawn_pty_description(
            super::description::PtyDescriptionUpdate::Unchanged,
            &prompt,
        );
        Self {
            origin,
            handoff: Default::default(),
            prompt,
            pty_description,
            keep_open: false,
            env: Default::default(),
            binary_path: None,
            agent_type: None,
            rows: 24,
            cols: 80,
            name: None,
            cwd: None,
            args: None,
            model: None,
            print_mode: false,
            output_format: None,
            scope: None,
            capabilities: None,
        }
    }
}

#[derive(Debug)]
pub(crate) enum SpawnError {
    Capacity,
    InvalidRequest(String),
    Message(String),
    NotStarted(String),
    CapabilityDenied(crate::agent_capabilities::Capability),
}

impl From<String> for SpawnError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}
impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Capacity => f.write_str("Max concurrent sessions reached"),
            Self::InvalidRequest(message) | Self::Message(message) | Self::NotStarted(message) => {
                f.write_str(message)
            }
            Self::CapabilityDenied(capability) => write!(
                f,
                "This agent lacks the '{}' capability. TUIC fixed its capabilities at spawn; text sent to the agent cannot change them.",
                capability.as_str()
            ),
        }
    }
}
impl std::error::Error for SpawnError {}

/// Live process identity and delivery state; presentation belongs to adapters.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SpawnedSession {
    #[serde(skip)]
    pub(crate) process_id: Option<u32>,
    pub session_id: String,
    pub task_id: Option<String>,
    pub name: String,
    pub server_ts: u64,
    pub parent_session_id: Option<String>,
    pub launch_warning: Option<String>,
    pub prompt_deferred: bool,
}

pub(crate) fn validate_handoff(state: &AppState, request: &SpawnRequest) -> Result<(), SpawnError> {
    if let Some(item) = &request.handoff.work_item
        && item.source == crate::bots::work::Source::Request
    {
        crate::bots::work::execute_at(
            &state.data_dir.join(crate::db::TUIC_DB),
            crate::bots::work::Command::Get { id: item.id.clone() },
        )
        .map_err(|error| match error {
            crate::bots::BotError::NotFound | crate::bots::BotError::InvalidInput { .. } => {
                SpawnError::InvalidRequest(format!(
                    "Request '{}' does not exist; delegate a direct task with 'prompt' and omit 'work_item'",
                    item.id
                ))
            }
            error => SpawnError::Message(error.to_string()),
        })?;
    }
    request
        .handoff
        .validate()
        .map_err(SpawnError::InvalidRequest)
}

/// Manual adapters share preparation and registration without blocking the async runtime.
pub(crate) async fn spawn_agent(
    state: Arc<AppState>,
    caller: super::Authority,
    request: SpawnRequest,
) -> Result<SpawnedSession, SpawnError> {
    tokio::task::spawn_blocking(move || {
        spawn_with_identity(&state, caller, &request, None, None, None)
    })
    .await
    .map_err(|error| SpawnError::Message(error.to_string()))?
}

/// Only the launch journal may reserve a PTY identity before side effects.
pub(crate) fn spawn_with_identity(
    state: &Arc<AppState>,
    caller: crate::launch_service::Authority,
    request: &SpawnRequest,
    mcp_session_id: Option<&str>,
    managed_parent_cwd: Option<&str>,
    identity: Option<(&str, Option<&str>)>,
) -> Result<SpawnedSession, SpawnError> {
    // Owner authority, like the HTTP route guard in agent_routes.rs.
    if !caller.is_owner() {
        return Err(SpawnError::Message(
            ("Agent spawning is restricted to localhost or authenticated connections").into(),
        ));
    }
    let managed = request.origin.is_managed();
    let keep_open = request.keep_open;
    validate_handoff(state, request)?;
    let mut prompt = request.prompt.clone();
    let caller_env = &request.env;
    let pty_description = request.pty_description.clone();
    if state.session_maps.sessions.len() >= MAX_CONCURRENT_SESSIONS {
        return Err(SpawnError::Capacity);
    }

    // Resolve agent binary — run config name takes priority, then literal agent type
    let agents_cfg = crate::config::load_agents_config();
    let (binary_path, resolved) = if let Some(path) = request.binary_path.as_deref() {
        let expanded = crate::cli::expand_tilde(path);
        let p = std::path::Path::new(&expanded);
        if !p.is_absolute() {
            return Err(SpawnError::Message(
                ("binary_path must be an absolute path").into(),
            ));
        }
        if !p.is_file() {
            return Err(SpawnError::Message(
                ("binary_path does not point to an existing file").into(),
            ));
        }
        (expanded, None)
    } else {
        let agent_type_raw = request.agent_type.as_deref().unwrap_or("claude");
        let rc = resolve_run_config(agent_type_raw, &agents_cfg);
        let bin_raw = rc.command.as_deref().unwrap_or(&rc.agent_type);
        let bin = crate::cli::expand_tilde(bin_raw);
        let detection = crate::agent::detect_agent_binary_sync(bin.clone());
        match detection.path {
            Some(p) => (p, Some(rc)),
            None => {
                return Err(SpawnError::Message(format!(
                    "Agent binary '{}' not found",
                    bin
                )));
            }
        }
    };

    let rows = request.rows;
    let cols = request.cols;
    if let Err(msg) = super::validation::validate_terminal_size(rows, cols) {
        return Err(SpawnError::Message(msg));
    }

    // Canonical agent type for this spawn: a resolved direct Codex
    // executable wins over the configured bucket; otherwise use the run
    // config key or raw agent_type. Pre-set below so argv finalization,
    // parser gates, hooks, and session events share one CLI identity.
    let configured_agent_type: Option<String> = resolved
        .as_ref()
        .map(|rc| rc.agent_type.clone())
        .or_else(|| request.agent_type.as_deref().map(|s| s.to_string()));
    let effective_agent_type = if managed {
        resolve_spawn_agent_type(&binary_path, configured_agent_type.as_deref())
    } else {
        request.agent_type.clone()
    };
    let effective_model = request
        .model
        .as_deref()
        .or_else(|| resolved.as_ref().and_then(|rc| rc.model.as_deref()));
    let codex_wrapper_warning =
        codex_wrapper_launch_warning(effective_agent_type.as_deref(), &binary_path);

    let requested_name = request.name.clone();
    let peer_name = requested_name
        .clone()
        .unwrap_or_else(|| "agent".to_string());

    let session_id = identity
        .map(|(session, _)| session.to_string())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    // Resolve caller's tuic_session from their MCP session via the O(1) reverse map.
    // Only set when caller is a registered peer — drives multi-agent context + TUIC_PARENT.
    let caller_tuic: Option<String> = identity
        .and_then(|(_, parent)| parent.map(str::to_string))
        .or_else(|| {
            mcp_session_id.and_then(|sid| state.mcp.to_session.get(sid).map(|e| e.value().clone()))
        });

    let engagement = if managed {
        let mut parent_contract = caller_tuic.as_deref().and_then(|parent| {
            state
                .session_maps
                .session_states
                .get(parent)
                .and_then(|session| session.engagement_contract.clone())
        });
        // ACP bot parents have no PTY SessionState. Their durable bot binding is
        // the same identity used by the ACP launch manager.
        if parent_contract.is_none()
            && let Some(parent) = caller_tuic.as_deref()
        {
            let path = crate::db::path(crate::db::TUIC_DB);
            let contract = match crate::bots::contracts::pinned_for_peer(&path, parent)
                .map_err(SpawnError::Message)?
            {
                Some(contract) => Some(contract),
                None => crate::bots::contracts::for_launch(
                    &path,
                    &crate::config::config_dir(),
                    parent,
                    None,
                )
                .map_err(SpawnError::Message)?,
            };
            parent_contract = contract.map(|contract| contract.binding);
        }
        crate::bots::contracts::for_launch(
            &crate::db::path(crate::db::TUIC_DB),
            &crate::config::config_dir(),
            &session_id,
            parent_contract.as_ref(),
        )
        .map_err(SpawnError::Message)?
    } else {
        None
    };
    if engagement.is_some() && (request.print_mode || effective_agent_type.is_none()) {
        return Err(SpawnError::Message(
            if request.print_mode {
                "Engagement contracts do not support print_mode; omit print_mode and repeat agent action=spawn."
            } else {
                "Engagement contracts require a supported agent type; repeat agent action=spawn with agent_type=claude or agent_type=codex."
            }
            .into(),
        ));
    }

    prompt = request
        .handoff
        .prompt(
            &prompt,
            engagement
                .as_ref()
                .map(|contract| contract.binding.version.as_str()),
        )
        .map_err(SpawnError::Message)?;

    // Resolved before any side effect: it decides whether this spawn makes a
    // child, and so which capability set the child gets.
    let spawn_parent = caller_tuic
        .clone()
        .or_else(|| mcp_session_id.map(pending_parent_id));
    let capabilities = if managed {
        crate::agent_capabilities::spawn_set(
            state,
            request.capabilities.as_ref(),
            spawn_parent.is_some(),
            caller_tuic.as_deref(),
        )
        .map_err(SpawnError::CapabilityDenied)?
    } else {
        None
    };

    // Effective cwd: an explicit `cwd` arg wins; otherwise inherit the SPAWNING
    // agent's working dir (its PTY session's cwd). Without this the child runs in
    // the TUIC process's own cwd AND its session carries no cwd, so the frontend
    // `session-created` handler can't match it to the parent's repo and drops the
    // tab into whatever repo the desktop user has focused (the active-repo
    // fallback). Inheriting the parent cwd lands both the process and the tab in
    // the parent agent's repo.
    let effective_cwd = resolve_effective_spawn_cwd(
        state,
        request.cwd.as_deref(),
        managed_parent_cwd,
        caller_tuic.as_deref(),
        mcp_session_id,
    );

    // Effective prompt: context and the parent repository's child contract
    // prepended for managed-peer spawns, unchanged otherwise.
    let contract = match caller_tuic.as_deref().map(|parent| {
        child_contract(
            state,
            parent,
            managed_parent_cwd,
            &[
                ("name", Some(peer_name.as_str())),
                ("session_id", Some(session_id.as_str())),
                ("parent", Some(parent)),
                ("cwd", effective_cwd.as_deref()),
                ("agent_type", effective_agent_type.as_deref()),
                ("model", effective_model),
            ],
        )
    }) {
        Some(Err(error)) => return Err(SpawnError::Message(error)),
        Some(Ok(contract)) => contract,
        None => None,
    };
    let effective_prompt = build_spawn_prompt(
        &prompt,
        caller_tuic.as_deref(),
        &session_id,
        &peer_name,
        contract.as_deref(),
    );

    let attachment_dir =
        match crate::attachments::prepare_session_directory(&state.data_dir, "pty", &session_id) {
            Ok(directory) => directory,
            Err(error) => return Err(SpawnError::Message(error)),
        };

    let mut cmd = CommandBuilder::new(crate::windows_launch::resolve_launch_program(
        &binary_path,
        std::env::var_os("PATH").as_deref(),
    ));
    crate::pty::sanitize_pty_parent_env(&mut cmd);

    let mut screen_env = resolved
        .as_ref()
        .map(|rc| rc.env.clone())
        .unwrap_or_default();
    // Run-config values are defaults; caller values take precedence.
    if let Some(ref rc) = resolved {
        for (k, v) in &rc.env {
            cmd.env(k, v);
        }
    }
    for (k, v) in caller_env {
        if managed && (k == "TUIC_SESSION" || k == "TUIC_PARENT") {
            continue;
        }
        cmd.env(k, v);
        screen_env.insert(k.clone(), v.clone());
    }
    if managed
        && let Err(error) = apply_managed_claude_tmpdir(&mut cmd, effective_agent_type.as_deref())
    {
        return Err(SpawnError::Message(error));
    }
    let mut env_keys: Vec<_> = screen_env.keys().collect();
    env_keys.sort();
    tracing::debug!(
        ?env_keys,
        "Agent spawn environment applied (values redacted)"
    );
    let binding = crate::pty::PtyBindingGuard::new(state, &session_id);
    if managed {
        // Managed identity wins over run-config and caller environment.
        if let Some(ref parent) = caller_tuic {
            cmd.env("TUIC_PARENT", parent);
        } else {
            cmd.env_remove("TUIC_PARENT");
        }
        crate::pty::bind_pty_identity(state, &mut cmd, &session_id, None);
    }
    crate::pty::apply_agent_screen_env(&mut cmd, &screen_env);

    // Choose argv and its delivery rule before composing the launch arguments.
    // Authored run configs keep positional substitution; interactive explicit
    // args and built-in templates may defer the prompt through the PTY.
    let template;
    let (args, delivery) = if !managed {
        match request.args.as_deref() {
            Some(args) => (args, SpawnPromptDelivery::Literal),
            None => (&[][..], SpawnPromptDelivery::ManualPrompt),
        }
    } else if let Some(args) = request.args.as_deref() {
        (args, SpawnPromptDelivery::Explicit)
    } else if let Some(ref rc) = resolved {
        if let Some(args) = rc.args.as_deref() {
            let delivery = if rc.default_config && is_direct_codex_executable(&binary_path) {
                SpawnPromptDelivery::Explicit
            } else if is_direct_executable(&binary_path, &rc.agent_type) {
                SpawnPromptDelivery::RunConfig
            } else {
                SpawnPromptDelivery::WrapperRunConfig
            };
            (args, delivery)
        } else {
            template = crate::agent::default_prompt_args(effective_agent_type.as_deref().unwrap_or_default()).ok_or_else(|| {
                SpawnError::Message(format!(
                    "Don't know how to spawn agent '{name}' with a prompt. Pass explicit args with a {{prompt}} placeholder, e.g. args=[\"--message\", \"{{prompt}}\"], or configure a run config named '{name}' in Settings -> Agents.",
                    name = rc.agent_type
                ))
            })?;
            (template.as_slice(), SpawnPromptDelivery::DefaultTemplate)
        }
    } else if is_direct_codex_executable(&binary_path) {
        template = crate::agent::default_prompt_args("codex").unwrap_or_default();
        (template.as_slice(), SpawnPromptDelivery::DefaultTemplate)
    } else {
        (&[][..], SpawnPromptDelivery::BarePrompt)
    };
    let default_template = matches!(delivery, SpawnPromptDelivery::DefaultTemplate);
    let saved_launch = effective_agent_type
        .as_deref()
        .filter(|_| managed)
        .and_then(|agent_type| {
            // By name, as the run config has it: the shell integration then adds TUIC's
            // own arguments to the resumed agent.
            let program = resolved.as_ref().map_or_else(
                || binary_path.clone(),
                |rc| crate::cli::expand_tilde(rc.command.as_deref().unwrap_or(&rc.agent_type)),
            );
            // A built-in template only delivers the task.
            let options = if default_template { &[][..] } else { args };
            let options = merge_mcp_params_into_args(
                agent_type,
                options,
                effective_model,
                false,
                None,
                default_template,
            )
            .ok()?;
            let launch = crate::agent_session::SavedLaunch::new(
                agent_type,
                &program,
                options,
                resolved.as_ref().and_then(|rc| rc.name.as_deref()),
                |name| Some(cmd.get_env(name)?.to_string_lossy().into_owned()),
            )
            .inspect_err(|reason| {
                tracing::warn!(
                    session_id,
                    agent_type,
                    reason,
                    "The launch command is not saved for a resume"
                );
            });
            Some(launch)
        });
    let (mut launch_args, deferred_initial_prompt) = compose_mcp_spawn_args(McpSpawnArgs {
        agent_type: effective_agent_type.as_deref().unwrap_or_default(),
        args,
        prompt: &effective_prompt,
        model: effective_model,
        print_mode: request.print_mode,
        output_format: request.output_format.as_deref(),
        delivery,
    })
    .map_err(SpawnError::Message)?;
    if let Some(agent_type) = effective_agent_type
        .as_deref()
        .or((!managed).then_some("claude"))
    {
        let spawned_child = caller_tuic.is_some() || mcp_session_id.is_some();
        if managed {
            crate::pty::apply_spawned_child_env(&mut cmd, spawned_child);
        }
        if let Some(contract) = &engagement {
            let instructions = crate::launch_instructions::prepare_contract(
                &attachment_dir,
                agent_type,
                spawned_child,
                &contract.text,
                &crate::config::load_app_config(),
                &agents_cfg,
            )
            .map_err(SpawnError::Message)?;
            launch_args = crate::agent_hook_launch::launch_args_with_contract(
                agent_type,
                &binary_path,
                &launch_args,
                &crate::config::config_dir(),
                &attachment_dir,
                &instructions,
            )
            .map_err(SpawnError::Message)?;
            instructions
                .apply_env(&mut cmd, agent_type)
                .map_err(SpawnError::Message)?;
        } else {
            launch_args = crate::agent_hook_launch::launch_args_for(
                agent_type,
                &binary_path,
                &launch_args,
                &crate::config::config_dir(),
                &attachment_dir,
                spawned_child,
            );
            crate::launch_instructions::apply_env_for(
                &mut cmd,
                agent_type,
                &launch_args,
                &crate::config::config_dir(),
                spawned_child,
            );
        }
    }
    let skip_trust_dialog = effective_agent_type
        .as_deref()
        .and_then(|agent_type| agents_cfg.agents.get(agent_type))
        .and_then(|settings| settings.skip_trust_dialog)
        .unwrap_or(true);
    if managed && effective_agent_type.as_deref() == Some("codex") {
        // A pending Codex update shows an Update now / Skip prompt before
        // the composer, and a managed child waits on it forever (1373).
        launch_args.insert(0, "-c".to_string());
        launch_args.insert(1, "check_for_update_on_startup=false".to_string());
    }
    if managed && skip_trust_dialog && effective_agent_type.as_deref() == Some("codex") {
        let cwd = effective_cwd
            .as_deref()
            .map(crate::cli::expand_tilde)
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::current_dir().ok());
        let Some(cwd) = cwd else {
            return Err(SpawnError::Message(
                ("Cannot resolve Codex spawn cwd for trust override").into(),
            ));
        };
        let cwd = match tuic_ipc::paths::canonicalize_verbatim(&cwd) {
            Ok(path) => path,
            Err(error) => {
                return Err(SpawnError::Message(format!(
                    "Cannot resolve Codex spawn cwd for trust override: {error}"
                )));
            }
        };
        launch_args.insert(0, "-c".to_string());
        launch_args.insert(
            1,
            // Inline table, not a dotted key: Codex splits a `-c` key on every
            // `.`, so `projects."<cwd>".trust_level` never matches the path
            // (every real path holds a dot) and the trust prompt stays.
            format!(
                "projects={{{}={{trust_level=\"trusted\"}}}}",
                serde_json::to_string(&crate::fs::portable_spelling(&cwd.to_string_lossy()))
                    .expect("path serializes")
            ),
        );
    }
    if managed && effective_agent_type.as_deref() == Some("ego") {
        let inherited: Vec<&str> = crate::agent_mcp::BRIDGE_ENV_VARS
            .into_iter()
            .filter(|name| cmd.get_env(name).is_some())
            .collect();
        launch_args = match crate::agent_hook_launch::managed_ego_launch_args(
            &binary_path,
            launch_args,
            skip_trust_dialog,
            &attachment_dir,
            &inherited,
        ) {
            Ok(args) => args,
            Err(error) => {
                return Err(SpawnError::Message(format!(
                    "Cannot write the ego MCP server file: {error}"
                )));
            }
        };
    }
    let mut launch_receipt = crate::prompt_receipt::PromptReceipt::capture(
        &effective_prompt,
        match request.origin {
            SpawnOrigin::Managed => "TUIC managed spawn / build_spawn_prompt",
            SpawnOrigin::OwnerHttp => "TUIC HTTP agent spawn",
        },
        &launch_args,
        effective_cwd.as_deref(),
        deferred_initial_prompt.is_some(),
    );
    launch_receipt.saved_launch = saved_launch;
    let expects_first_turn = deferred_initial_prompt.is_some()
        || effective_agent_type.as_deref().is_some_and(|agent| {
            crate::launch_instructions::opens_interface_with_prompt(
                agent,
                &binary_path,
                &launch_args,
                &effective_prompt,
            )
        });
    for arg in launch_args {
        cmd.arg(arg);
    }
    if let Some(ref cwd) = effective_cwd {
        cmd.cwd(crate::cli::expand_tilde(cwd));
    }

    let scoped_environment = request
        .scope
        .as_deref()
        .map(|scope| state.secrets.scope_environment(scope))
        .transpose()
        .map_err(SpawnError::InvalidRequest)?;
    if capabilities.is_none()
        && let Err(error) = crate::agent_capabilities::save_root(&state.data_dir, &session_id)
    {
        return Err(SpawnError::NotStarted(if managed {
            format!("Cannot persist root capabilities: {error}")
        } else {
            error
        }));
    }
    if let Some(set) = &capabilities {
        if let Err(error) = crate::agent_capabilities::save(&state.data_dir, &session_id, set) {
            return Err(SpawnError::NotStarted(format!(
                "Cannot persist capabilities: {error}"
            )));
        }
        state
            .agent_capabilities
            .insert(session_id.clone(), set.clone());
    }
    // The argv assembly above can bail out with an error response, so it
    // cannot live inside the retry closure; the built command is cloned
    // per attempt instead (`spawn_command` consumes it).
    let (pair, child) = match crate::pty::spawn_pty_pair_with_retry(
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        },
        || {
            let mut command = cmd.clone();
            if let Some(environment) = &scoped_environment {
                environment.apply_to(&mut command);
            }
            if !managed {
                crate::pty::bind_pty_identity(state, &mut command, &session_id, None);
            }
            command
        },
    ) {
        Ok(pair_and_child) => pair_and_child,
        Err(e) => {
            state.unbind_live_pty(&session_id);
            return Err(SpawnError::Message(e));
        }
    };
    let process_id = child.process_id();
    let writer = match pair.master.take_writer() {
        Ok(w) => w,
        Err(e) => {
            state.unbind_live_pty(&session_id);
            return Err(SpawnError::Message(format!(
                "Failed to get PTY writer: {}",
                e
            )));
        }
    };
    let reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(e) => {
            state.unbind_live_pty(&session_id);
            return Err(SpawnError::Message(format!(
                "Failed to get PTY reader: {}",
                e
            )));
        }
    };

    if let Some(environment) = &scoped_environment {
        state.secrets.bind_scope(&session_id, environment);
    }
    let paused = Arc::new(AtomicBool::new(false));
    // Pre-set the session's agent type so agent_active_for_parse is true
    // from the first output chunk and intent/suggest tokens are parsed
    // without waiting on foreground polling. Seeded before registration
    // because that is what publishes `session-created`.
    let mut session_state = crate::state::SessionState {
        spawn_root_role: crate::state::SpawnRootRole::DirectProgram,
        ..Default::default()
    };
    if effective_agent_type.is_some() {
        session_state.hook_instrumented =
            crate::pty::hook_instrumented_for(&agents_cfg, effective_agent_type.as_deref());
        session_state.seed_configured_agent(effective_agent_type.clone());
    }
    state
        .session_maps
        .session_states
        .insert(session_id.clone(), session_state);
    state.agent_reports.seed_work_item(
        &session_id,
        &session_id,
        request.handoff.work_item.as_ref(),
    );
    // Prefill-only TUIs (codex): the task was withheld from argv — queue it
    // now so the BUSY→IDLE flush types it (text + CR) the moment the child's
    // TUI reaches its ready prompt. Queued AFTER session_states is inserted:
    // flush_pending_injections requires agent_type to treat this session as
    // an injectable agent. Same delivery path as peer messages (story 091).
    let prompt_deferred = deferred_initial_prompt.is_some();
    if let Some(initial_prompt) = deferred_initial_prompt {
        state.pending_initial_prompts.insert(
            session_id.clone(),
            crate::state::PendingInitialPrompt::new(initial_prompt.clone()),
        );
        state
            .pending_injections
            .entry(session_id.clone())
            .or_default()
            .push_back(crate::state::PendingInjection::initial_prompt(
                initial_prompt,
            ));
    }
    // `spawn_parent`, resolved above, also names the parent in the
    // session-created broadcast and the parent map entry below.
    // What the UI is told. A placeholder matches no tab, and nothing
    // corrects the tab once `register` resolves it; the session row does,
    // on the next reload.
    // DEFERRED (2026-09-23) — push the resolved parent live when
    // `link_pending_children_to_parent` swaps the placeholder. Needs a new
    // bus event, SSE arm and desktop emit; until then the tag shows only
    // after a reload for a caller that spawns before it registers.
    let published_parent = spawn_parent.clone().filter(|p| !is_pending_parent(p));
    // Buffers, alias, metrics, grid watch and the session-created
    // broadcast, sharing one helper with session::spawn_pty_session so the
    // VT screen can only ever be built at the geometry the PTY was opened
    // with.
    binding.disarm();
    let effective_cwd = crate::launch_service::session::register_pty_session(
        state,
        &session_id,
        PtySession {
            launch_receipt: Some(launch_receipt),
            writer: Arc::new(Mutex::new(writer)),
            master: pair.master,
            _child: child,
            paused: paused.clone(),
            worktree: None,
            initial_cwd: effective_cwd.clone(),
            cwd: effective_cwd,
            display_name: requested_name.clone(),
            // A spawn name is pinned like `rename is_custom=true`.
            display_name_is_custom: requested_name.is_some(),
            display_name_from_spawn: requested_name.is_some(),
            is_remote: true,
            shell: binary_path.clone(),
        },
        rows,
        cols,
        effective_agent_type.clone(),
        None,
        published_parent.clone(),
    );
    if let Some(contract) = &engagement {
        contract.record(
            &mut state
                .session_maps
                .session_states
                .entry(session_id.clone())
                .or_default(),
        );
    }
    crate::prompt_receipt::adopt_mcp_instructions(state, &session_id);
    let cwd_str = effective_cwd.clone();

    #[cfg(feature = "desktop")]
    {
        let print_mode = request.print_mode;
        let app_handle = state.app_handle.read().clone();
        if (!managed || !print_mode)
            && let Some(ref app) = app_handle
        {
            crate::launch_service::session::emit_native_agent_session_created(
                |event, payload| {
                    let _ = app.emit(event, payload);
                },
                state,
                &session_id,
                cwd_str.as_deref(),
                effective_agent_type.as_deref(),
                requested_name.as_deref(),
                published_parent.as_deref(),
            );
        }
    }
    state.set_pty_description(&session_id, pty_description);
    if managed {
        // A reserved identity without a parent belongs to a workflow or an automation.
        if identity.is_none_or(|(_, parent)| parent.is_some()) {
            state.spawned_agents.insert(session_id.clone());
        }
        // Workflow launches reach this spawn too: one first-run policy.
        state.managed_first_run.insert(
            session_id.clone(),
            crate::state::ManagedFirstRun {
                expects_first_turn,
                answer_trust: skip_trust_dialog
                    && effective_agent_type.as_deref() == Some("claude"),
                ..Default::default()
            },
        );

        // Every managed child is a peer immediately, independent of whether
        // its initial prompt runs or its own MCP bridge has connected yet.
        state.peer_agents.insert(
            session_id.clone(),
            crate::state::PeerAgent {
                tuic_session: session_id.clone(),
                mcp_session_id: String::new(), // filled when child connects via MCP
                name: peer_name.clone(),
                project: effective_cwd.clone(),
                registered_at: now_unix_ms(),
            },
        );
        state.agent_inbox.entry(session_id.clone()).or_default();
        if let Some(capabilities) = capabilities {
            state
                .agent_capabilities
                .insert(session_id.clone(), capabilities);
        }
    }

    // Bidirectional communication additionally needs an identified
    // parent. The child receives TUIC_PARENT + the spawn preamble; the
    // parent receives the child target in the response below.
    // Run-owned launches also carry their explicit hold policy even when
    // their owner is a scheduler rather than a peer with an inbox.
    if keep_open {
        state.keep_open_sessions.insert(session_id.clone());
    }
    if let Some(parent_id) = spawn_parent {
        journal_hand_off(
            state,
            crate::progress::ProgressKind::Delegated,
            &parent_id,
            &session_id,
            Some(&peer_name),
            &prompt,
        );
        state
            .session_maps
            .session_parent
            .insert(session_id.clone(), parent_id);
    }
    if state.pending_initial_prompts.contains_key(&session_id) {
        let watchdog_state = Arc::clone(state);
        let watchdog_session = session_id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(INITIAL_PROMPT_DELIVERY_TIMEOUT).await;
            crate::pty::notify_initial_prompt_timeout_if_pending(
                &watchdog_state,
                &watchdog_session,
            );
        });
    }

    let spawn_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    // Managed callers receive a durable task handle after the PTY is live.
    // Phone launches return only the session ID and do not retain output for a task.
    let task_id = managed.then(|| {
        state.tasks.create(
            crate::tasks::TaskKind::AgentSpawn,
            &task_owner_identity(caller_tuic.as_deref(), mcp_session_id),
            Some(&session_id),
        )
    });

    // Register the task and parent before EOF can settle a fast child.
    spawn_reader_thread(reader, paused, session_id.clone(), state.clone(), None);

    Ok(SpawnedSession {
        process_id,
        session_id,
        task_id,
        name: peer_name,
        server_ts: spawn_ts,
        parent_session_id: caller_tuic,
        launch_warning: codex_wrapper_warning,
        prompt_deferred,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: argv composition confuses configured positional delivery with
    // interactive injection, or drops authored argv with an empty task.
    #[test]
    fn spawn_prompt_delivery_preserves_argv_and_deferred_task() {
        use SpawnPromptDelivery::*;
        let cases = [
            (
                Explicit,
                "--profile review",
                "task",
                "--profile review --model chosen;Some(\"task\")",
            ),
            (
                RunConfig,
                "--profile review",
                "task",
                "--profile review --model chosen task;None",
            ),
            (
                Explicit,
                "exec {prompt}",
                "task",
                "exec task --model chosen;None",
            ),
            (
                DefaultTemplate,
                "{prompt}",
                "task",
                "--model chosen;Some(\"task\")",
            ),
            (Literal, "literal {prompt}", "task", "literal {prompt};None"),
            (Literal, "", "", ";None"),
            (
                ManualPrompt,
                "",
                "task",
                "--print --output-format json --model chosen task;None",
            ),
            (
                ManualPrompt,
                "",
                "",
                "--print --output-format json --model chosen ;None",
            ),
            (DefaultTemplate, "exec {prompt}", "", "--model chosen;None"),
            (RunConfig, "exec {prompt}", "", "exec  --model chosen;None"),
            (
                BarePrompt,
                "",
                "task",
                "--print --output-format json --model chosen task;None",
            ),
            (
                BarePrompt,
                "",
                "",
                "--print --output-format json --model chosen;None",
            ),
        ];
        for (delivery, args, prompt, expected) in cases {
            let args = args
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>();
            let bare = matches!(delivery, BarePrompt | ManualPrompt);
            let (argv, deferred) = compose_mcp_spawn_args(McpSpawnArgs {
                agent_type: "codex",
                args: &args,
                prompt,
                model: Some("chosen"),
                print_mode: bare,
                output_format: bare.then_some("json"),
                delivery,
            })
            .unwrap();
            assert_eq!(format!("{};{deferred:?}", argv.join(" ")), expected);
        }
    }

    // Catches: a manual launch receives managed Codex flags, expands literal
    // placeholders, or lets caller env replace its stable identity.
    #[cfg(unix)]
    #[tokio::test]
    async fn manual_origins_preserve_child_argv_and_stable_identity() {
        let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(root.path().join("config"));
        let mut agents = crate::config::AgentsConfig {
            launch_instructions: Some(String::new()),
            ..Default::default()
        };
        agents
            .agents
            .entry("codex".into())
            .or_default()
            .prevent_alt_screen = Some(false);
        crate::config::save_agents_config(Default::default(), agents).unwrap();
        // Test-owned process, not an emulation of an external agent CLI.
        let probe = crate::test_support::fake_ssh_script(
            "launch-origin-probe",
            "{ printf 'ARG=<%s>\\n' \"$@\"; printf 'IDENTITY=<%s>\\nDONE\\n' \"$TUIC_SESSION\"; } > \"$PROBE_OUTPUT\"; read unused",
            "exit /b 0",
        );
        let origin = SpawnOrigin::OwnerHttp;
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let output_path = root.path().join("child.txt");
        let mut request = SpawnRequest::new(origin, "must not replace literal argv".into());
        request.binary_path = Some(probe.to_string_lossy().into_owned());
        request.agent_type = Some("codex".into());
        request.args = Some(vec!["literal".into(), "{prompt}".into()]);
        request.model = Some("ignored-model".into());
        request.print_mode = true;
        request.output_format = Some("ignored-format".into());
        request.env.insert(
            "PROBE_OUTPUT".into(),
            output_path.to_string_lossy().into_owned(),
        );
        request
            .env
            .insert("TUIC_SESSION".into(), "must-not-win".into());
        let child = spawn_agent(state.clone(), super::super::Authority::Internal, request)
            .await
            .unwrap();
        let observed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let text = std::fs::read_to_string(&output_path).unwrap_or_default();
                if text.ends_with("DONE\n") {
                    break text;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
        let identity = &child.session_id;
        let capability_path = state.data_dir.join("agent-capabilities").join(format!(
            "{}.json",
            crate::agent_capabilities::file_stem(identity)
        ));
        let saved_capabilities = std::fs::read(capability_path);
        // Stop the owned probe even when readiness failed.
        super::super::session::close(&state, &child.session_id, "test complete");
        assert_eq!(
            observed.unwrap(),
            format!(
                "ARG=<literal>\nARG=<{{prompt}}>\nARG=<-c>\nARG=<notify=[\"{}\"]>\nIDENTITY=<{identity}>\nDONE\n",
                root.path()
                    .join("config/agent-hooks/codex-notify.sh")
                    .display()
            )
        );
        assert_eq!(saved_capabilities.unwrap(), b"null");
        assert_eq!(child.task_id, None);
    }

    // Catches: a non-MCP typed caller bypasses authority/dimension guards and
    // creates a PTY or reserves identity before the request can be refused.
    #[test]
    fn typed_spawn_refuses_before_creating_a_session() {
        let state = Arc::new(crate::state::tests_support::make_test_app_state());
        let mut request = SpawnRequest::new(SpawnOrigin::Managed, "perform task".into());
        request.binary_path = Some(
            std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        request.rows = 0;
        for (authority, expected) in [
            (
                crate::launch_service::Authority::Caller { owner: false },
                "Agent spawning is restricted to localhost or authenticated connections",
            ),
            (
                crate::launch_service::Authority::Internal,
                "rows must be between 1 and 500, got 0",
            ),
        ] {
            let error =
                spawn_with_identity(&state, authority, &request, None, None, None).unwrap_err();
            assert_eq!(error.to_string(), expected);
            assert!(state.session_maps.sessions.is_empty());
            assert!(state.session_maps.live_pty_by_tuic_session.is_empty());
        }
    }
}
