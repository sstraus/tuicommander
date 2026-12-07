import { beforeEach, describe, expect, it, vi } from "vitest";

vi.unmock("../../stores/appLogger");

import "../mocks/tauri";
import { ACTION_NAMES, type ActionName, DEFAULT_BINDINGS, normalizeCombo } from "../../keybindingDefaults";
import { createKeybindingsStore } from "../../stores/keybindings";
import { mockInvoke } from "../mocks/tauri";

describe("keybindingDefaults", () => {
	describe("ACTION_NAMES", () => {
		it("contains all expected actions", () => {
			const expected: ActionName[] = [
				"zoom-in",
				"zoom-out",
				"zoom-reset",
				"new-terminal",
				"close-terminal",
				"split-vertical",
				"split-horizontal",
				"run-command",
				"edit-command",
				"toggle-markdown",
				"toggle-notes",
				"toggle-file-browser",
				"clear-scrollback",
				"toggle-settings",
				"toggle-task-queue",
				"reopen-closed-tab",
				"toggle-sidebar",
				"prev-tab",
				"next-tab",
				"clear-terminal",
				"toggle-git-ops",
				"toggle-help",
				"find-in-terminal",
				"command-palette",
				"activity-dashboard",
			];
			for (const name of expected) {
				expect(ACTION_NAMES).toContain(name);
			}
		});

		it("includes switch-tab-N actions (1-9)", () => {
			for (let i = 1; i <= 9; i++) {
				expect(ACTION_NAMES).toContain(`switch-tab-${i}`);
			}
		});

		it("includes switch-branch-N actions (1-9)", () => {
			for (let i = 1; i <= 9; i++) {
				expect(ACTION_NAMES).toContain(`switch-branch-${i}`);
			}
		});
	});

	describe("DEFAULT_BINDINGS", () => {
		it("has a binding for every action", () => {
			for (const name of ACTION_NAMES) {
				expect(DEFAULT_BINDINGS).toHaveProperty(name);
				expect(typeof DEFAULT_BINDINGS[name as ActionName]).toBe("string");
			}
		});

		it("binds answers-only to Cmd+Alt+R", () => {
			expect(DEFAULT_BINDINGS["answers-only"]).toBe("Cmd+Alt+R");
		});

		it("binds run-command to Cmd+Shift+R so Cmd+R stays a reload", () => {
			expect(DEFAULT_BINDINGS["run-command"]).toBe("Cmd+Shift+R");
			expect(DEFAULT_BINDINGS["reload-tab"]).toBe("Cmd+R");
		});

		it("leaves edit-command unbound: Cmd+Alt+R belongs to answers-only", () => {
			expect(DEFAULT_BINDINGS["edit-command"]).toBe("");
		});

		it("binds the hands-free toggle to Cmd+Alt+V", () => {
			// TEST-CHANGE: Boss approved the formerly unbound action default on 2026-10-16.
			expect(DEFAULT_BINDINGS["toggle-hands-free"]).toBe("Cmd+Alt+V");
		});

		it("has no duplicate key combos", () => {
			// Find duplicates for a better error message
			const seen = new Map<string, string[]>();
			for (const [action, combo] of Object.entries(DEFAULT_BINDINGS)) {
				if (!combo) continue; // unbound actions don't count
				const normalized = normalizeCombo(combo);
				if (!seen.has(normalized)) seen.set(normalized, []);
				seen.get(normalized)!.push(action);
			}
			const duplicates = [...seen.entries()].filter(([, actions]) => actions.length > 1);
			expect(duplicates).toEqual([]);
		});
	});

	describe("normalizeCombo", () => {
		it("lowercases the key", () => {
			expect(normalizeCombo("Cmd+D")).toBe("cmd+d");
		});

		it("sorts modifiers alphabetically", () => {
			expect(normalizeCombo("Shift+Cmd+D")).toBe("cmd+shift+d");
			expect(normalizeCombo("Cmd+Shift+D")).toBe("cmd+shift+d");
		});

		it("handles Alt modifier", () => {
			expect(normalizeCombo("Cmd+Alt+\\")).toBe("alt+cmd+\\");
		});

		it("normalizes single key (no modifiers)", () => {
			expect(normalizeCombo("Escape")).toBe("escape");
		});

		it("handles Ctrl as separate from Cmd", () => {
			expect(normalizeCombo("Cmd+Ctrl+1")).toBe("cmd+ctrl+1");
		});

		it("returns empty string for empty input", () => {
			expect(normalizeCombo("")).toBe("");
		});
	});
});

describe("keybindingsStore", () => {
	let store: ReturnType<typeof createKeybindingsStore>;

	beforeEach(() => {
		store = createKeybindingsStore();
		vi.clearAllMocks();
	});

	describe("defaults (no overrides)", () => {
		it("resolves default action for a known combo", () => {
			// Store not hydrated — should still have defaults
			expect(store.getActionForCombo("cmd+shift+d")).toBe("toggle-git-ops");
		});

		it("returns display key for an action", () => {
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Shift+D");
		});

		it("returns undefined for unknown combo", () => {
			expect(store.getActionForCombo("cmd+shift+z")).toBeUndefined();
		});

		it("returns undefined key for unknown action", () => {
			expect(store.getKeyForAction("nonexistent-action" as ActionName)).toBeUndefined();
		});
	});

	describe("hydrate with overrides", () => {
		it("applies user overrides from loaded config", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: "Cmd+Y" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			// Override should work
			expect(store.getActionForCombo("cmd+y")).toBe("toggle-git-ops");
			// Old combo should no longer map to toggle-diff
			expect(store.getActionForCombo("cmd+shift+d")).toBeUndefined();
			// Display key should reflect override
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Y");
		});

		it("unbinds action when key is empty string", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: "" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			expect(store.getActionForCombo("cmd+shift+d")).toBeUndefined();
			expect(store.getKeyForAction("toggle-git-ops")).toBeUndefined();
		});

		it("unbinds action when key is null", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: null }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			expect(store.getActionForCombo("cmd+shift+d")).toBeUndefined();
			expect(store.getKeyForAction("toggle-git-ops")).toBeUndefined();
		});

		it("ignores invalid action names in overrides", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "bogus-action", key: "Cmd+Y" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			// bogus-action should not appear in lookup
			expect(store.getActionForCombo("cmd+y")).toBeUndefined();
			// Existing defaults should still work
			expect(store.getActionForCombo("cmd+shift+d")).toBe("toggle-git-ops");
		});

		it("preserves unmodified defaults after hydrate", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: "Cmd+Y" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			// Other defaults should still work
			expect(store.getActionForCombo("cmd+shift+m")).toBe("toggle-markdown");
			expect(store.getActionForCombo("cmd+t")).toBe("new-terminal");
		});

		it("handles missing keybindings file gracefully", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					// File doesn't exist — returns empty array
					return Promise.resolve([]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			// All defaults should work
			expect(store.getActionForCombo("cmd+shift+d")).toBe("toggle-git-ops");
		});

		it("handles invoke failure gracefully", async () => {
			const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});

			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.reject(new Error("file not found"));
				}
				return Promise.resolve(undefined);
			});

			// Should not throw
			await store.hydrate();

			// All defaults should still work
			expect(store.getActionForCombo("cmd+shift+d")).toBe("toggle-git-ops");
			// Verify the error was logged (error level: hydrate failure disables persistence)
			expect(errorSpy).toHaveBeenCalledWith(
				"[config]",
				"Failed to load keybindings overrides — persistence disabled for this session",
			);
			errorSpy.mockRestore();
		});
	});

	describe("getAllBindings", () => {
		it("returns all action-to-key mappings", () => {
			const all = store.getAllBindings();
			expect(all["toggle-git-ops"]).toBe("Cmd+Shift+D");
			expect(all["new-terminal"]).toBe("Cmd+T");
		});

		it("reflects overrides after hydrate", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: "Cmd+Y" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();

			const all = store.getAllBindings();
			expect(all["toggle-git-ops"]).toBe("Cmd+Y");
		});
	});

	describe("setOverride", () => {
		it("overrides a binding and updates lookups", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.setOverride("toggle-git-ops", "Cmd+Y");

			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Y");
			expect(store.getActionForCombo("cmd+y")).toBe("toggle-git-ops");
			expect(store.getActionForCombo("cmd+shift+d")).toBeUndefined();
		});

		it("calls save_keybindings with overrides", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.hydrate();
			await store.setOverride("toggle-git-ops", "Cmd+Y");

			expect(mockInvoke).toHaveBeenCalledWith("save_keybindings", {
				base: expect.anything(),
				config: [{ action: "toggle-git-ops", key: "Cmd+Y" }],
			});
		});

		it("removes override when set to the default value", async () => {
			mockInvoke.mockResolvedValue(undefined);

			// First override to something different
			await store.setOverride("toggle-git-ops", "Cmd+Y");
			expect(store.isOverridden("toggle-git-ops")).toBe(true);

			// Then set back to default
			await store.setOverride("toggle-git-ops", "Cmd+Shift+D");
			expect(store.isOverridden("toggle-git-ops")).toBe(false);
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Shift+D");
		});
	});

	describe("resetAction", () => {
		it("reverts a single action to its default", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.setOverride("toggle-git-ops", "Cmd+Y");
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Y");

			await store.resetAction("toggle-git-ops");
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Shift+D");
			expect(store.isOverridden("toggle-git-ops")).toBe(false);
		});
	});

	describe("resetAll", () => {
		it("clears all overrides and reverts to defaults", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.setOverride("toggle-git-ops", "Cmd+Y");
			await store.setOverride("new-terminal", "Cmd+N");

			await store.resetAll();

			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Shift+D");
			expect(store.getKeyForAction("new-terminal")).toBe("Cmd+T");
			expect(store.isOverridden("toggle-git-ops")).toBe(false);
			expect(store.isOverridden("new-terminal")).toBe(false);
		});

		it("persists empty overrides array", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.hydrate();
			await store.setOverride("toggle-git-ops", "Cmd+Y");
			await store.resetAll();

			expect(mockInvoke).toHaveBeenLastCalledWith("save_keybindings", { base: expect.anything(), config: [] });
		});
	});

	describe("unbind (explicit conflict-replace, story 1279-ff10)", () => {
		it("unbind removes both lookups for the action", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.hydrate();
			await store.unbind("toggle-git-ops");

			expect(store.getKeyForAction("toggle-git-ops")).toBeUndefined();
			expect(store.getActionForCombo("cmd+shift+d")).toBeUndefined();
			// Persisted as an explicit null override so hydrate restores it as unbound
			expect(mockInvoke).toHaveBeenLastCalledWith("save_keybindings", {
				base: expect.anything(),
				config: [{ action: "toggle-git-ops", key: null }],
			});
		});

		it("unbind(displaced) + setOverride(new, combo) yields a single binding", async () => {
			// Simulates the confirm-conflict-replace UI flow: user wants `new-terminal`
			// on Cmd+Shift+D (currently bound to `toggle-git-ops`). The UI must
			// explicitly unbind the displaced action, not rely on first-writer-wins
			// in rebuildMaps.
			mockInvoke.mockResolvedValue(undefined);

			await store.unbind("toggle-git-ops");
			await store.setOverride("new-terminal", "Cmd+Shift+D");

			// Combo resolves ONLY to the new action — no ambiguity.
			expect(store.getActionForCombo("cmd+shift+d")).toBe("new-terminal");
			// Displaced action has no key at all.
			expect(store.getKeyForAction("toggle-git-ops")).toBeUndefined();
			// And the new action has the combo.
			expect(store.getKeyForAction("new-terminal")).toBe("Cmd+Shift+D");
		});
	});

	describe("pre-hydrate write protection", () => {
		it("does not persist before hydrate", async () => {
			mockInvoke.mockResolvedValue(undefined);

			await store.setOverride("toggle-git-ops", "Cmd+Y");

			const saves = mockInvoke.mock.calls.filter((c: unknown[]) => c[0] === "save_keybindings");
			expect(saves).toHaveLength(0);
			// State still updates locally
			expect(store.getKeyForAction("toggle-git-ops")).toBe("Cmd+Y");
		});

		it("does not persist when hydrate failed", async () => {
			mockInvoke.mockImplementation((cmd: string) =>
				cmd === "load_keybindings" ? Promise.reject(new Error("no backend")) : Promise.resolve(undefined),
			);

			await store.hydrate();
			await store.setOverride("toggle-git-ops", "Cmd+Y");

			const saves = mockInvoke.mock.calls.filter((c: unknown[]) => c[0] === "save_keybindings");
			expect(saves).toHaveLength(0);
		});
	});

	describe("isOverridden", () => {
		it("returns false for default bindings", () => {
			expect(store.isOverridden("toggle-git-ops")).toBe(false);
		});

		it("returns true after setOverride", async () => {
			mockInvoke.mockResolvedValue(undefined);
			await store.setOverride("toggle-git-ops", "Cmd+Y");
			expect(store.isOverridden("toggle-git-ops")).toBe(true);
		});

		it("returns true after hydrate with overrides", async () => {
			mockInvoke.mockImplementation((cmd: string) => {
				if (cmd === "load_keybindings") {
					return Promise.resolve([{ action: "toggle-git-ops", key: "Cmd+Y" }]);
				}
				return Promise.resolve(undefined);
			});

			await store.hydrate();
			expect(store.isOverridden("toggle-git-ops")).toBe(true);
		});
	});
});
