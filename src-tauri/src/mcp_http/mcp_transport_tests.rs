// Used only by unix-only tests.
#[cfg_attr(windows, allow(unused_imports))]
use super::super::mcp_transport_session_agent::SUBMIT_ACK_MIN_MS;
use super::super::mcp_transport_session_agent::WAIT_DEFAULT_MS;
use super::super::mcp_transport_session_agent::WAIT_EFFECTIVE_MAX_MS;
use super::super::mcp_transport_session_agent::WAIT_MAX_MS;
use super::super::mcp_transport_session_agent::clamp_wait_timeout;
use super::super::mcp_transport_session_agent::description_update;
use super::super::mcp_transport_session_agent::handle_agent;
use super::super::mcp_transport_session_agent::handle_agent_unified;
use super::super::mcp_transport_session_agent::parse_session_action;
use super::super::mcp_transport_session_agent::session_wait_met;
use super::super::mcp_transport_session_agent::uses_agent_command_injection;
use super::super::spawn_adapter::spawn_response;
use super::*;
#[cfg(unix)]
use crate::PtySession;
use crate::launch_service::description::INFERRED_PTY_DESCRIPTION_MAX_CHARS;
use crate::launch_service::description::PtyDescriptionUpdate;
use crate::launch_service::description::resolve_spawn_pty_description;
use crate::launch_service::session::suspend_refusal;
use crate::launch_service::spawn::McpSpawnArgs;
use crate::launch_service::spawn::SpawnPromptDelivery;
use crate::launch_service::spawn::apply_managed_claude_tmpdir;
use crate::launch_service::spawn::build_spawn_prompt;
use crate::launch_service::spawn::compose_mcp_spawn_args;
use crate::launch_service::spawn::finalize_explicit_spawn_args;
use crate::launch_service::spawn::finalize_spawn_args;
use crate::launch_service::spawn::is_direct_codex_executable;
use crate::launch_service::spawn::merge_mcp_params_into_args;
#[cfg_attr(windows, allow(unused_imports))]
use crate::launch_service::spawn::resolve_effective_spawn_cwd;
use crate::launch_service::spawn::resolve_run_config;
use crate::launch_service::spawn::resolve_spawn_agent_type;
use crate::launch_service::spawn::script_callback_command;
use crate::launch_service::spawn::substitute_prompt_in_args;
use crate::mcp_http::mcp_transport;
use parking_lot::Mutex;
use portable_pty::CommandBuilder;
#[cfg(unix)]
use portable_pty::PtySize;
#[cfg(unix)]
use std::sync::atomic::AtomicBool;
include!("mcp_transport_transport_tests.rs");
#[cfg(unix)]
#[path = "mcp_transport_reconnect_fixture_tests.rs"]
mod reconnect_fixture_tests;
include!("mcp_transport_catalogue_tests.rs");
include!("action_slices_tests.rs");
include!("session_input_read_tests.rs");
include!("recipient_candidates_tests.rs");
include!("mcp_transport_peer_tests.rs");
#[cfg(unix)]
include!("mcp_transport_peer_identity_tests.rs");
include!("mcp_transport_session_agent_tests.rs");
include!("mcp_transport_literal_read_tests.rs");
#[cfg(unix)]
include!("suspended_sessions_tests.rs");
#[cfg(unix)]
include!("restored_parent_tests.rs");
include!("mcp_transport_ancillary_tests.rs");
#[cfg(unix)]
include!("mcp_transport_registration_tests.rs");
#[cfg(unix)]
include!("agent_capabilities_tests.rs");
#[cfg(unix)]
include!("caller_role_tests.rs");
#[cfg(unix)]
include!("tool_usage_tests.rs");
#[cfg(feature = "ipc-mock-test")]
#[path = "settings_mock_ipc_tests.rs"]
mod settings_mock_ipc_tests;
include!("mcp_transport_neutral_tests.rs");
