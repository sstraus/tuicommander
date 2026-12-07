import { afterEach, beforeEach, vi } from "vitest";

/**
 * Mock for @tauri-apps/api/core
 * Note: __TAURI_INTERNALS__ is set globally in setup.ts
 */
type CommandHandler = (args?: Record<string, unknown>) => unknown | Promise<unknown>;
const commands = new Map<string, CommandHandler>();
// DEFERRED (2026-12-05) — recorded config/reply fixtures need a sanitized backend capture;
// keep intentional test replies explicit rather than inventing shared backend defaults.

/** Register only replies the test intentionally supplies, including void commands. */
export function registerTauriCommand(command: string, handler: CommandHandler): void {
	commands.set(command, handler);
}

export function registerVoidTauriCommands(...names: string[]): void {
	for (const name of names) registerTauriCommand(name, () => undefined);
}

/**
 * Always-on background reads and writes that stores and hooks fire on their own (app init,
 * settings, repositories). Their reply is irrelevant to almost every test, but an unregistered
 * command logs an error that tests asserting a specific log would otherwise trip over. A test
 * that cares overrides one with registerTauriCommand; any other command stays strict.
 */
const BACKGROUND_COMMANDS = [
	"load_repo_local_config",
	"list_remote_connections",
	"load_pane_layout",
	"save_activity",
	"remote_connection_statuses",
	"save_notification_config",
	"github_update_paths",
	"load_config",
	"load_ui_prefs",
	"load_repo_settings",
	"load_repo_defaults",
	"load_prompt_library",
	"load_notification_config",
	"load_agents_config",
	"list_tunnel_profiles",
	"automation_action",
	"set_ansi_colors",
	"list_themes",
	"load_mcp_upstreams",
	"settings_action",
	"load_keybindings",
	"warm_content_index",
	"github_poll_repo",
	"get_config_defaults",
	"ego_perimeter",
	"mdkb_status",
	"get_home_directory",
	"get_cli_status",
	"set_hot_repos",
	"save_repositories",
	"clear_repo_caches",
	"clear_logs",
	"get_voice_targets",
	"check_microphone_permission",
	"push_log",
	"get_dictation_config",
	"load_activity",
	"set_terminal_theme_colors",
	"ack_background_snapshot",
];
beforeEach(() => registerVoidTauriCommands(...BACKGROUND_COMMANDS));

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
