import { cleanup, render } from "@solidjs/testing-library";
import { For, onMount } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { getSessionConnection } from "../../transportRuntime";

/**
 * After a UI reload, initApp re-adopts each surviving PTY with `add({ sessionId })`.
 * Creating the terminal mounts its component inside the same store write, and the
 * component picks its grid transport at mount from the session's connection. The
 * session must therefore resolve to its owning connection inside that mount.
 * Catches: sessionToTerminal written after setState in add()/register(), which
 * binds a re-adopted remote session to the local grid channel (#3166-6e11).
 */
describe("terminal session lookup at mount", () => {
	afterEach(() => {
		cleanup();
		terminalsStore._testCancelPendingTimers();
	});

	function mountProbe(seen: Map<string, string | undefined>) {
		render(() => (
			<For each={terminalsStore.getIds()}>
				{(id) => {
					onMount(() => {
						const sid = terminalsStore.get(id)?.sessionId;
						if (sid) seen.set(sid, getSessionConnection(sid));
					});
					return null;
				}}
			</For>
		));
	}

	repositoriesStore.add({
		path: "/remote/repo",
		displayName: "repo",
		initials: "R",
		isGitRepo: true,
		connectionId: "conn-1",
	});
	repositoriesStore._testCancelPendingSave();

	it("add() of a remote session resolves its connection inside the mount", () => {
		const seen = new Map<string, string | undefined>();
		mountProbe(seen);
		terminalsStore.add({ sessionId: "remote-add", fontSize: 14, name: "t", cwd: "/remote/repo", awaitingInput: null });
		expect(seen.has("remote-add")).toBe(true);
		expect(seen.get("remote-add")).toBe("conn-1");
	});

	it("register() of a remote session resolves its connection inside the mount", () => {
		const seen = new Map<string, string | undefined>();
		mountProbe(seen);
		terminalsStore.register("term-reg", {
			sessionId: "remote-register",
			fontSize: 14,
			name: "t",
			cwd: "/remote/repo",
			awaitingInput: null,
		});
		expect(seen.has("remote-register")).toBe(true);
		expect(seen.get("remote-register")).toBe("conn-1");
	});
});
