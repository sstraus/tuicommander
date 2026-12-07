import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { useActiveTerminalSync } from "../../hooks/useActiveTerminalSync";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";

const flushEffects = () => Promise.resolve();

describe("useActiveTerminalSync", () => {
	let dispose: (() => void) | undefined;

	const addTerminal = (tuicSession: string | null = "agent-session") =>
		terminalsStore.add({
			sessionId: null,
			fontSize: 14,
			name: "Test terminal",
			cwd: "/repo",
			awaitingInput: null,
			tuicSession,
		});

	const startSync = async () => {
		createRoot((rootDispose) => {
			dispose = rootDispose;
			useActiveTerminalSync();
		});
		await flushEffects();
	};

	beforeEach(() => {
		for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
		for (const path of repositoriesStore.getPaths()) repositoriesStore.remove(path);
		repositoriesStore._testCancelPendingSave();
	});

	afterEach(() => {
		dispose?.();
		dispose = undefined;
		repositoriesStore._testCancelPendingSave();
	});

	it("persists the last active terminal on its owning branch", async () => {
		const id = addTerminal();
		repositoriesStore.add({ path: "/repo", displayName: "Repo" });
		repositoriesStore.setWorkspace("/repo", "main", { worktreePath: "/repo" });
		repositoriesStore.addTerminalToWorkspace("/repo", "main", id);
		await startSync();

		terminalsStore.setActive(id);

		expect(repositoriesStore.state.repositories["/repo"].workspaces.main.lastActiveTerminal).toBe(id);
	});
});
