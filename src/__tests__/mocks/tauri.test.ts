import { invoke } from "@tauri-apps/api/core";
import { expect, it } from "vitest";
import appDefaults from "../fixtures/settings-concurrency/app-defaults.json";
import { registerTauriCommand, registerVoidTauriCommands } from "./tauri";

// Catches: an unregistered/typo command looks like a successful void reply.
it("strict IPC replies distinguish unknown commands from intentional void commands", async () => {
	await expect(invoke("unregistered_test_command")).rejects.toThrow(
		'unmocked Tauri command "unregistered_test_command"',
	);
	registerVoidTauriCommands("intentional_void");
	await expect(invoke("intentional_void")).resolves.toBeUndefined();
	registerTauriCommand("intentional_data", (args) => ({ value: args?.value }));
	await expect(invoke("intentional_data", { value: 42 })).resolves.toEqual({ value: 42 });
});

// Catches: absent JSON documents returning void instead of the native null reply.
it("background JSON document reads return the native empty document", async () => {
	for (const command of ["load_activity", "load_keybindings", "load_pane_layout"]) {
		await expect(invoke(command)).resolves.toBeNull();
	}
});

// Catches: absent repo settings and empty native lists resolving as void.
it("background repo and connection reads return native empty values", async () => {
	await expect(invoke("load_repo_local_config", { repoPath: "/repo" })).resolves.toBeNull();
	await expect(invoke("load_repo_settings")).resolves.toEqual({ repos: {} });
	await expect(invoke("list_remote_connections")).resolves.toEqual([]);
	await expect(invoke("remote_connection_statuses")).resolves.toEqual([]);
	await expect(invoke("list_tunnel_profiles")).resolves.toEqual([]);
});

// Catches: default settings and voice list reads resolving as successful void.
it("background settings and voice reads return data for an empty checkout", async () => {
	await expect(invoke("load_repo_defaults")).resolves.toMatchObject({
		base_branch: "automatic",
		prompt_on_create: true,
		after_merge: "archive",
	});
	await expect(invoke("load_mcp_upstreams")).resolves.toEqual({ servers: [] });
	await expect(invoke("get_voice_targets")).resolves.toEqual([]);
});

// Catches: successful background reads that resolve to void instead of the native empty or unconfigured reply.
it("background reads return native unconfigured replies", async () => {
	await expect(invoke("load_prompt_library")).resolves.toEqual({ prompts: [] });
	await expect(invoke("load_ui_prefs")).resolves.toMatchObject({ sidebar_visible: true, sidebar_width: 300 });
	await expect(invoke("load_notification_config")).resolves.toMatchObject({ enabled: true, volume: 0.5 });
	await expect(invoke("list_themes")).resolves.toEqual([]);
	await expect(invoke("get_cli_status")).resolves.toEqual({
		installed: false,
		path: null,
		version_match: false,
		auto_updatable: false,
		prompt_dismissed: false,
	});
	await expect(invoke("mdkb_status")).resolves.toEqual({
		available: false,
		connected: false,
		binaryPath: null,
		version: null,
	});
	await expect(invoke("check_microphone_permission")).resolves.toBe("not_determined");
});

// Catches: background configuration reads resolving to void or ignoring the RPC action.
it("background IPC reads return recorded data or a native rejection", async () => {
	await expect(invoke("load_agents_config")).resolves.toMatchObject({ hibernate_idle_minutes: 60 });
	await expect(invoke("get_config_defaults")).resolves.toMatchObject({ app: { font_size: 14 } });
	await expect(invoke("get_home_directory")).resolves.toBe("/test-home");
	await expect(invoke("get_dictation_config")).resolves.toMatchObject({ enabled: false, language: "auto" });
	await expect(invoke("ego_perimeter")).rejects.toMatchObject({ code: "notConfigured" });
	await expect(invoke("automation_action", { input: { action: "list" } })).resolves.toEqual([]);
	await expect(invoke("automation_action", { input: { action: "delete" } })).rejects.toThrow("unmocked");
	await expect(
		invoke("settings_action", { request: { action: "publish_plugin_keybinding_actions", actions: [] } }),
	).resolves.toMatchObject({ applied: true, persisted: false });
});

// Catches: the default data read silently reverting to void or sharing mutable config between calls.
it("load_config returns a fresh copy of the recorded app defaults", async () => {
	const first = await invoke<typeof appDefaults>("load_config");
	expect(first).toEqual(appDefaults);
	first.language = "modified";
	await expect(invoke("load_config")).resolves.toEqual(appDefaults);
});
