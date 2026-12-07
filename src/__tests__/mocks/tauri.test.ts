import { invoke } from "@tauri-apps/api/core";
import { expect, it } from "vitest";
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
