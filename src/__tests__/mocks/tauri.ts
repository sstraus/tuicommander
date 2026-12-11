import { afterEach, beforeEach, vi } from "vitest";
import { recordedConfig } from "../fixtures/recordedConfig";
import ipcReplies from "../fixtures/recordedIpcReplies.json";

/**
 * Mock for @tauri-apps/api/core
 * Note: __TAURI_INTERNALS__ is set globally in setup.ts
 */
type CommandHandler = (args?: Record<string, unknown>) => unknown | Promise<unknown>;
const commands = new Map<string, CommandHandler>();

/** Register only replies the test intentionally supplies, including void commands. */
export function registerTauriCommand(command: string, handler: CommandHandler): void {
	commands.set(command, handler);
}

export function registerVoidTauriCommands(...names: string[]): void {
	for (const name of names) registerTauriCommand(name, () => undefined);
}

export function recordedIpcReply<K extends keyof typeof ipcReplies>(command: K): (typeof ipcReplies)[K] {
	return structuredClone(ipcReplies[command]);
}

/** Always-on background commands whose native result is unit. */
const BACKGROUND_COMMANDS = [
	"save_activity",
	"save_notification_config",
	"github_update_paths",
	"set_ansi_colors",
	"warm_content_index",
	"github_poll_repo",
	"set_hot_repos",
	"save_repositories",
	"clear_repo_caches",
	"clear_logs",
	"push_log",
	"set_terminal_theme_colors",
	"ack_background_snapshot",
];
beforeEach(() => {
	registerVoidTauriCommands(...BACKGROUND_COMMANDS);
	registerTauriCommand("load_config", () => recordedConfig());
	for (const name of [
		"load_agents_config",
		"get_config_defaults",
		"get_home_directory",
		"load_mcp_upstreams",
		"get_mcp_upstream_status",
		"story_capabilities",
		"acp_workspace_root",
	] as const) {
		registerTauriCommand(name, () => recordedIpcReply(name));
	}
	registerTauriCommand("ego_perimeter", () => Promise.reject(recordedIpcReply("ego_perimeter")));
	registerTauriCommand("settings_action", (args) => {
		if ((args?.request as { action?: string } | undefined)?.action === "publish_plugin_keybinding_actions") {
			return recordedIpcReply("publish_plugin_keybinding_actions");
		}
		throw new Error("unmocked settings action — register an intentional reply");
	});
	registerTauriCommand("automation_action", (args) => {
		if ((args?.input as { action?: string } | undefined)?.action === "list") {
			return recordedIpcReply("automation_list");
		}
		throw new Error("unmocked automation action — register an intentional reply");
	});
	// Dictation is disabled in the isolated recorder. Model the Rust empty-file
	// defaults on a host with no downloaded speech assets.
	registerTauriCommand("get_dictation_config", () => ({
		enabled: false,
		hotkey: "F5",
		language: "auto",
		model: "large-v3-turbo",
		device: null,
		long_press_ms: 400,
		auto_send: true,
		rms_threshold: 0.001,
		no_speech_threshold: 0.6,
		hands_free_hold_back_ms: 1500,
		hands_free_activation_phrase: "",
		hands_free_notify_model: true,
		hands_free_start_notice: "",
		hands_free_earcons: true,
		hands_free_listening: true,
		hands_free_spoken_replies: true,
		speech_command: [],
		speech_engine: "edge",
		speech_edge_voice: "",
		speech_voice: "",
		speech_volume_db: -18,
		speech_levelling: 0.67,
		model_idle_unload_minutes: 20,
		recovered_from_corruption: false,
	}));
	// Native replies for absent files, no installed tools and no microphone grant.
	registerTauriCommand("load_prompt_library", () => ({ prompts: [] }));
	registerTauriCommand("load_ui_prefs", () => ({
		sidebar_visible: true,
		sidebar_width: 300,
		diff_panel_visible: false,
		markdown_panel_visible: false,
		notes_panel_visible: false,
		file_browser_panel_visible: false,
		plan_panel_visible: false,
		git_panel_visible: false,
		outline_panel_visible: false,
		references_panel_visible: false,
		ai_chat_panel_visible: false,
		file_browser_view_mode: "tree",
		sidebar_density: "auto",
		mobile_theme: "commander",
		diff_panel_width: 400,
		markdown_panel_width: 400,
		notes_panel_width: 350,
		plan_panel_width: 350,
		git_panel_width: 380,
		settings_nav_width: 232,
		settings_expert_mode: false,
		diff_view_mode: "split",
		detached_panels: {},
		github_section_collapsed: {},
		tasks_view_preferences: {},
		split_widths: {},
	}));
	registerTauriCommand("load_notification_config", () => ({
		enabled: true,
		volume: 0.5,
		sounds: { question: true, error: true, completion: true, warning: true, info: true, attention: true },
		silence_remote_completions: true,
		toasts_in_bell: true,
		pr_native_notifications: true,
	}));
	registerTauriCommand("list_themes", () => []);
	registerTauriCommand("get_cli_status", () => ({
		installed: false,
		path: null,
		version_match: false,
		auto_updatable: false,
		prompt_dismissed: false,
	}));
	registerTauriCommand("mdkb_status", () => ({ available: false, connected: false, binaryPath: null, version: null }));
	registerTauriCommand("check_microphone_permission", () => "not_determined");
	// Missing files fall back to the Rust config types' defaults.
	registerTauriCommand("load_repo_defaults", () => ({
		base_branch: "automatic",
		copy_ignored_files: false,
		copy_untracked_files: false,
		setup_script: "",
		run_script: "",
		archive_script: "",
		worktree_storage: "sibling",
		prompt_on_create: true,
		delete_branch_on_remove: true,
		auto_archive_merged: false,
		archive_retention_days: 0,
		orphan_cleanup: "ask",
		orphan_cleanup_countdown_seconds: 10,
		pr_merge_strategy: "squash",
		after_merge: "archive",
		auto_fetch_interval_minutes: 0,
		auto_delete_on_pr_close: "off",
	}));
	// The harness starts with no live ACP attachments.
	registerTauriCommand("get_voice_targets", () => []);
	// The Rust JSON document loader returns Value::default() (null) when these
	// files are absent. Tests for populated documents register their own replies.
	for (const name of ["load_activity", "load_keybindings", "load_pane_layout"]) {
		registerTauriCommand(name, () => null);
	}
	// Model a checkout with no repo overrides, saved connections or tunnel profiles.
	registerTauriCommand("load_repo_local_config", () => null);
	registerTauriCommand("load_repo_settings", () => ({ repos: {} }));
	for (const name of ["list_remote_connections", "remote_connection_statuses", "list_tunnel_profiles"]) {
		registerTauriCommand(name, () => []);
	}
});

const strictInvoke = async (command: string, args?: Record<string, unknown>): Promise<unknown> => {
	const handler = commands.get(command);
	if (!handler) throw new Error(`unmocked Tauri command "${command}" — register an intentional reply`);
	return handler(args);
};
// biome-ignore lint/suspicious/noExplicitAny: tests narrow command arguments per command
export const mockInvoke = vi.fn<(command: string, args?: any) => any>(strictInvoke);

afterEach(() => {
	commands.clear();
	mockInvoke.mockReset();
	mockInvoke.mockImplementation(strictInvoke);
});

vi.mock("@tauri-apps/api/core", () => ({
	invoke: mockInvoke,
	// Mirrors the real rewrite (asset://localhost/<path>) so anything rendering
	// a relative image path against a baseDir works instead of throwing.
	convertFileSrc: (path: string) => `asset://localhost${path.startsWith("/") ? "" : "/"}${path}`,
}));

vi.mock("@tauri-apps/api/event", () => ({
	listen: vi.fn().mockResolvedValue(vi.fn()),
	emit: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@tauri-apps/api/window", () => ({
	getCurrentWindow: vi.fn(() => ({
		listen: vi.fn().mockResolvedValue(vi.fn()),
		setTitle: vi.fn().mockResolvedValue(undefined),
	})),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
	open: vi.fn().mockResolvedValue(null),
	ask: vi.fn().mockResolvedValue(false),
	message: vi.fn().mockResolvedValue(undefined),
}));

// The file pickers moved off the plugin and onto our own guarded command — see
// utils/nativeDialog.ts. The plugin mock above stays for `ask`/`message`, which
// did not move.
vi.mock("../../utils/nativeDialog", () => ({
	openDialog: vi.fn().mockResolvedValue(null),
	saveDialog: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
	openUrl: vi.fn().mockResolvedValue(undefined),
}));
