import { describe, expect, it, vi } from "vitest";

// Separate file: the unload flag is one-way per document, so it would leak into
// every later test in pluginLoader.test.ts.
vi.mock("../../plugins/pluginModuleImport", () => ({
	importPluginModule: vi.fn(() => Promise.reject(new TypeError("Importing a module script failed."))),
}));
vi.mock("../../plugins/pluginRegistry", () => ({
	pluginRegistry: {
		register: vi.fn(),
		unregister: vi.fn(),
		notifyStateChange: vi.fn(),
		dispatchStructuredEvent: vi.fn(),
	},
}));
vi.mock("../../stores/pluginStore", () => ({
	pluginStore: {
		registerPlugin: vi.fn(),
		updatePlugin: vi.fn(),
		getLogger: vi.fn(() => ({ info: vi.fn(), error: vi.fn(), warn: vi.fn() })),
		removePlugin: vi.fn(),
	},
}));

import { loadUserPlugins } from "../../plugins/pluginLoader";
import { importPluginModule } from "../../plugins/pluginModuleImport";
import { appLogger } from "../../stores/appLogger";
import { registerTauriCommand } from "../mocks/tauri";

describe("plugin import during document unload", () => {
	it("does not report imports aborted by a WebView reload as failures — catches one ERROR per plugin on every reload", async () => {
		registerTauriCommand("list_user_plugins", () => [
			{ id: "aborted", name: "Aborted", version: "1.0.0", minAppVersion: "0.1.0", main: "main.js", capabilities: [] },
		]);
		const error = vi.spyOn(appLogger, "error");
		window.dispatchEvent(new Event("pagehide"));
		vi.useFakeTimers();
		try {
			const loading = loadUserPlugins(false);
			await vi.runAllTimersAsync();
			await loading;
		} finally {
			vi.useRealTimers();
		}
		expect(importPluginModule).toHaveBeenCalledTimes(1);
		expect(error.mock.calls.filter(([source]) => source === "plugin")).toEqual([]);
	});
});
