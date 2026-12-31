import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { testInScope } from "../helpers/store";
import { registerTauriCommand } from "../mocks/tauri";

type Workspace = { savedTerminals?: Array<Record<string, unknown>> };
type Disk = { repos: Record<string, { workspaces: Record<string, Workspace> }> } & Record<string, unknown>;

const REPO = "/Gits/alpha";

const saved = (name: string, over: Record<string, unknown> = {}) => ({
	name,
	cwd: REPO,
	fontSize: 14,
	agentType: "claude",
	agentSessionId: `session-${name}`,
	tuicSession: `tab-${name}`,
	agentLaunchCommand: null,
	alias: null,
	...over,
});

/** repositories.json is the only thing a restart keeps, so every case reads it back. */
describe("saved tabs on disk", () => {
	let disk: Disk;
	let resumeCommand: string | null;
	let resumeCheck: () => Promise<string | null>;
	const running: Array<{ repositoriesStore: { _testCancelPendingSave: () => void } }> = [];

	/** A fresh client of the same instance: its own stores over the shared file. */
	async function startClient() {
		vi.resetModules();
		registerTauriCommand("load_repositories", () => structuredClone(disk));
		registerTauriCommand("save_repositories", (args) => {
			const { repos } = args!.config as { repos: Array<{ id: string; after: never }> };
			for (const { id, after } of repos) disk.repos[id] = structuredClone(after);
		});
		vi.doMock("../../utils/agentSession", () => ({
			verifyAndBuildResumeCommand: () => resumeCheck(),
			resolveAgentResume: async () => ({ cmd: resumeCommand, verified: false }),
		}));
		const { createBranchSelectionCoordinator } = await import("../../hooks/git/createBranchSelectionCoordinator");
		const { repositoriesStore } = await import("../../stores/repositories");
		const { terminalsStore } = await import("../../stores/terminals");
		const { acceptResumeOffer, collectTerminalSnapshots, dismissResumeOffer, forgetSavedTerminal } = await import(
			"../../utils/savedTabs"
		);
		const { detectAgentForTerminal } = await import("../../hooks/useAgentPolling");
		const { handleIntentEvent, shouldApplyOscTitle } = await import("../../components/Terminal/intentTitle");
		const { listen } = await import("@tauri-apps/api/event");
		let foreground: string | null = null;
		let found: string | null = null;
		registerTauriCommand("get_session_foreground_process", () => foreground);
		registerTauriCommand("get_session_leaf_pid", () => null);
		registerTauriCommand("discover_agent_session", () => found && { sessionId: found, launchCommand: null });
		await repositoriesStore.hydrate();
		const coordinator = createBranchSelectionCoordinator({
			repo: { getDiffStats: async () => ({ additions: 0, deletions: 0 }) },
			pty: { canSpawn: async () => true },
			setStatusInfo: () => {},
			getDefaultFontSize: () => 14,
		});
		const client = {
			repositoriesStore,
			terminalsStore,
			acceptResumeOffer,
			dismissResumeOffer,
			forgetSavedTerminal,
			handleIntentEvent,
			shouldApplyOscTitle,
			/** The backend names the program in the foreground of the tab's PTY (null: the shell). */
			runs: (id: string, agentType: string | null, sessionId: string | null = null) => {
				foreground = agentType;
				found = sessionId;
				return detectAgentForTerminal(id, agentType ? "busy" : "idle");
			},
			open: () => coordinator.handleBranchSelect(REPO, "main"),
			/** The tab `session-created` builds for a PTY that another client started. */
			sessionArrives: (name: string, sessionId: string) => {
				const id = terminalsStore.add({
					sessionId,
					tuicSession: `tab-${name}`,
					fontSize: 14,
					name: "PTY: Session 3",
					cwd: REPO,
					awaitingInput: null,
					isExternallyCreated: true,
					agentType: null,
				});
				repositoriesStore.addTerminalToWorkspace(REPO, "main", id);
				return id;
			},
			/** Reads what another client wrote, as the `repositories-changed` broadcast makes it do. */
			sync: async () => {
				const changed = vi.mocked(listen).mock.calls.find(([name]) => name === "repositories-changed")![1];
				changed({ event: "repositories-changed", id: 0, payload: {} });
				const read = () => repositoriesStore.getWorkspace(REPO, "main")?.savedTerminals ?? [];
				await vi.waitFor(() => expect(read()).toEqual(disk.repos[REPO].workspaces.main.savedTerminals));
			},
			snapshot: async () => {
				repositoriesStore.snapshotTerminals(collectTerminalSnapshots());
				await repositoriesStore.flushSave();
			},
			/** Lets the debounced save (500 ms) reach the disk, as a quit after it would find it. */
			settle: async () => {
				await new Promise((resolve) => setTimeout(resolve, 600));
				await repositoriesStore.flushSave();
			},
			tab: (name: string) =>
				terminalsStore.getIds().find((id) => terminalsStore.get(id)?.tuicSession === `tab-${name}`)!,
		};
		running.push(client);
		return client;
	}

	const onDisk = () =>
		(disk.repos[REPO].workspaces.main.savedTerminals ?? []).map((tab) => [tab.tuicSession, tab.agentType]);

	beforeEach(() => {
		vi.useFakeTimers({ toFake: ["requestAnimationFrame", "cancelAnimationFrame"] });
		resumeCommand = "claude --resume x";
		resumeCheck = async () => resumeCommand;
		disk = {
			repos: {
				[REPO]: {
					path: REPO,
					displayName: "alpha",
					activeWorkspaceId: "main",
					workspaces: {
						main: {
							workspaceId: "main",
							branchName: "main",
							worktreePath: REPO,
							isMain: true,
							terminals: [],
							savedTerminals: [saved("a"), saved("b")],
						},
					},
				} as never,
			},
			repoOrder: [REPO],
			activeRepoPath: REPO,
			groups: {},
			groupOrder: [],
		};
	});

	afterEach(async () => {
		await vi.runAllTimersAsync();
		vi.useRealTimers();
		for (const client of running.splice(0)) client.repositoriesStore._testCancelPendingSave();
	});

	// Catches: agent tabs and their resume data are lost by a quit before the next snapshot.
	it("keeps every saved tab from the start of a restore, without a periodic snapshot", async () => {
		await testInScope(async () => {
			const client = await startClient();
			await client.open();
			await client.settle();

			expect(client.terminalsStore.getCount()).toBe(2);
			expect(onDisk()).toEqual([
				["tab-a", "claude"],
				["tab-b", "claude"],
			]);
		});
	});

	// Catches: the shell under an unanswered resume banner replacing the agent record.
	it("keeps the agent of a tab whose resume offer is still open", async () => {
		await testInScope(async () => {
			const client = await startClient();
			await client.open();
			await vi.waitFor(() =>
				expect(client.terminalsStore.get(client.tab("a"))?.pendingResumeCommand).toBe("claude --resume x"),
			);
			client.terminalsStore.update(client.tab("a"), { sessionId: "shell", agentType: null, agentSessionId: null });
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals?.[0]).toMatchObject({
				agentType: "claude",
				agentSessionId: "session-a",
			});

			client.dismissResumeOffer(client.tab("a"));
			await client.repositoriesStore.flushSave();
			expect(onDisk()).toEqual([
				["tab-a", null],
				["tab-b", "claude"],
			]);
		});
	});

	// Catches: a snapshot during the resume check, or after a check that failed, replacing
	// the agent record with the shell of its tab. No offer is on screen in either case.
	it("keeps the agent of a tab until its resume check answers", async () => {
		await testInScope(async () => {
			const kept = {
				tuicSession: "tab-a",
				agentType: "claude",
				agentSessionId: "session-a",
				agentLaunchCommand: "claude --model haiku",
			};
			disk.repos[REPO].workspaces.main.savedTerminals = [saved("a", kept)];
			let answer: (command: string | null) => void = () => {};
			let fail: (error: Error) => void = () => {};
			resumeCheck = () =>
				new Promise((resolve, reject) => {
					answer = resolve;
					fail = reject;
				});
			const record = () => disk.repos[REPO].workspaces.main.savedTerminals;
			/** The PTY of the restored tab starts, and its first state read finds a plain shell. */
			const restore = async () => {
				const client = await startClient();
				await client.open();
				client.terminalsStore.update(client.tab("a"), { sessionId: "shell", agentType: null, agentSessionId: null });
				await client.snapshot();
				expect(record()).toMatchObject([kept]);
				return client;
			};

			const failed = await restore();
			fail(new Error("connection lost"));
			await failed.settle();
			await failed.snapshot();
			expect(record()).toMatchObject([kept]);
			// The user starts another agent in that tab.
			failed.terminalsStore.update(failed.tab("a"), { agentType: "codex", agentSessionId: "session-new" });
			await failed.snapshot();
			expect(record()).toMatchObject([{ agentType: "codex", agentSessionId: "session-new" }]);

			disk.repos[REPO].workspaces.main.savedTerminals = [saved("a", kept)];
			const gone = await restore();
			answer(null);
			await gone.settle();
			await gone.snapshot();
			expect(record()).toMatchObject([{ tuicSession: "tab-a", agentType: null }]);
		});
	});

	// Catches: a page that outlives the server saves its dead tabs as plain shells, and
	// the next client to open the branch throws them away.
	it("survives two clients when one of them lost its sessions", async () => {
		await testInScope(async () => {
			const stale = await startClient();
			await stale.open();
			for (const id of stale.terminalsStore.getIds()) {
				stale.terminalsStore.update(id, { sessionId: `pty-${id}` });
				// What Terminal.tsx writes when the stream gives up.
				stale.terminalsStore.update(id, {
					shellState: "exited",
					sessionId: null,
					agentType: null,
					agentSessionId: null,
				});
			}
			await stale.snapshot();

			const fresh = await startClient();
			await fresh.open();
			await fresh.snapshot();

			expect(fresh.terminalsStore.get(fresh.tab("b"))).toMatchObject({
				agentType: "claude",
				agentSessionId: "session-b",
			});
			expect(onDisk()).toEqual([
				["tab-a", "claude"],
				["tab-b", "claude"],
			]);
		});
	});

	// Catches: a client that never opened the branch saves the shell under another client's
	// resume offer as a plain shell, and the agent record is gone after the next quit.
	it("keeps the agent when another client opens a branch this client never opened", async () => {
		await testInScope(async () => {
			const desktop = await startClient();
			const browser = await startClient();
			await browser.open();
			await vi.waitFor(() =>
				expect(browser.terminalsStore.get(browser.tab("a"))?.pendingResumeCommand).toBe("claude --resume x"),
			);
			browser.terminalsStore.update(browser.tab("a"), { sessionId: "pty-a", agentType: null, agentSessionId: null });
			const seen = desktop.sessionArrives("a", "pty-a");
			const kept = { name: "a", tuicSession: "tab-a", agentType: "claude", agentSessionId: "session-a" };
			const record = () =>
				disk.repos[REPO].workspaces.main.savedTerminals?.filter((tab) => tab.tuicSession === "tab-a");

			// Both clients save in turn and read each other's file.
			for (const [writer, reader] of [
				[desktop, browser],
				[browser, desktop],
				[desktop, browser],
			]) {
				await writer.snapshot();
				expect(record()).toMatchObject([kept]);
				await reader.sync();
			}

			// The user resumes the agent in the browser, then ends it: now the tab is a plain shell.
			desktop.terminalsStore.update(seen, { agentType: "claude", agentSessionId: "session-a" });
			await desktop.snapshot();
			desktop.terminalsStore.update(seen, { agentType: null, agentSessionId: null });
			await desktop.snapshot();
			expect(record()).toMatchObject([{ tuicSession: "tab-a", agentType: null }]);
		});
	});

	// Catches: a session spawned in a branch nobody opened yet erases its saved tabs.
	it("keeps and restores saved tabs beside a session that arrived first", async () => {
		await testInScope(async () => {
			const client = await startClient();
			const spawned = client.terminalsStore.add({
				sessionId: "spawned",
				tuicSession: "tab-new",
				fontSize: 14,
				name: "worker",
				cwd: REPO,
				awaitingInput: null,
				agentType: "codex",
			});
			client.repositoriesStore.addTerminalToWorkspace(REPO, "main", spawned);
			await client.snapshot();
			expect(onDisk().map(([id]) => id)).toEqual(["tab-new", "tab-a", "tab-b"]);

			await client.open();
			await client.open();
			expect(client.terminalsStore.getCount()).toBe(3);
			expect(client.terminalsStore.state.activeId).toBe(spawned);
		});
	});

	// Catches: opening the branch a tab moved away from erases the only record of that tab.
	it("keeps a moved tab when its old branch is opened before the next snapshot", async () => {
		await testInScope(async () => {
			const { main } = disk.repos[REPO].workspaces;
			disk.repos[REPO].workspaces.feat = {
				...main,
				workspaceId: "feat",
				branchName: "feat",
				worktreePath: "/Gits/alpha__wt/feat",
				isMain: false,
				savedTerminals: [],
			} as Workspace;
			main.savedTerminals = [saved("a")];
			const client = await startClient();
			await client.open();
			const id = client.tab("a");
			client.terminalsStore.update(id, { sessionId: "pty-a" });
			client.repositoriesStore.removeTerminalFromWorkspace(REPO, "main", id);
			client.repositoriesStore.addTerminalToWorkspace(REPO, "feat", id);
			await client.open();
			await client.settle();
			expect(onDisk()).toEqual([["tab-a", "claude"]]);

			await client.snapshot();
			expect(onDisk().map(([tab]) => tab)).not.toContain("tab-a");
			expect(disk.repos[REPO].workspaces.feat.savedTerminals).toMatchObject([{ tuicSession: "tab-a" }]);
		});
	});

	// Catches: a restart restoring two tabs of one identity, or none because the arriving
	// session does not know its agent while the resume offer is open.
	it("saves one record when another client's session of the same tab arrives", async () => {
		await testInScope(async () => {
			const client = await startClient();
			await client.open();
			const twin = client.terminalsStore.add({
				sessionId: "pty-other-client",
				tuicSession: "tab-a",
				fontSize: 14,
				name: "a",
				cwd: REPO,
				awaitingInput: null,
				agentType: null,
			});
			client.repositoriesStore.addTerminalToWorkspace(REPO, "main", twin);
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals).toMatchObject([
				{ tuicSession: "tab-a", agentType: "claude", agentSessionId: "session-a" },
				{ tuicSession: "tab-b" },
			]);

			client.terminalsStore.update(twin, { agentType: "claude", agentSessionId: "session-new" });
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals).toMatchObject([
				{ tuicSession: "tab-b" },
				{ tuicSession: "tab-a", sessionId: "pty-other-client", agentSessionId: "session-new" },
			]);
		});
	});

	// Catches: the shell that starts first erasing the known session id, so the next resume
	// opens another conversation. The shell answers before or after the command is typed, and
	// a startup program makes the backend name the agent before it runs.
	it.each([
		["pendingResumeCommand", "before"],
		["pendingResumeCommand", "after"],
		["pendingInitCommand", "before"],
		["pendingInitCommand", "after"],
	] as const)("keeps the known session id when the shell answers a %s %s it is typed", async (command, order) => {
		await testInScope(async () => {
			const record = () => disk.repos[REPO].workspaces.main.savedTerminals;
			const known = [{ tuicSession: "tab-a", agentType: "codex", agentSessionId: "session-a" }];
			disk.repos[REPO].workspaces.main.savedTerminals = [saved("a", { agentType: "codex" })];
			const client = await startClient();
			await client.open();
			await client.settle();
			const id = client.tab("a");
			client.terminalsStore.update(id, {
				sessionId: "shell",
				pendingResumeCommand: null,
				[command]: "codex resume session-a",
			});
			if (command === "pendingInitCommand") await client.runs(id, "codex");
			if (order === "before") await client.runs(id, null);
			client.terminalsStore.update(id, { [command]: null });
			if (order === "after") await client.runs(id, null);
			await client.snapshot();
			expect(record()).toMatchObject(known);

			await client.runs(id, "codex");
			await client.snapshot();
			expect(record()).toMatchObject(known);

			await client.runs(id, null);
			await client.runs(id, "codex");
			await client.snapshot();
			expect(record()).toMatchObject([{ tuicSession: "tab-a", agentType: "codex", agentSessionId: null }]);
		});
	});

	// Catches: a new agent in the shell of a refused offer taking over the refused session, and
	// a refusal erasing the session of an agent that the user started next to the offer.
	it.each([
		["a refused", null, null],
		["only the refused", "session-new", "session-new"],
	])("forgets %s session id", async (_case, startedByHand, kept) => {
		await testInScope(async () => {
			disk.repos[REPO].workspaces.main.savedTerminals = [saved("a", { agentType: "codex" })];
			const client = await startClient();
			await client.open();
			await client.settle();
			const id = client.tab("a");
			client.terminalsStore.update(id, { sessionId: "shell" });
			await client.runs(id, null);
			if (startedByHand) await client.runs(id, "codex", startedByHand);
			client.dismissResumeOffer(id);
			await client.runs(id, "codex");
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals).toMatchObject([
				{ tuicSession: "tab-a", agentType: "codex", agentSessionId: kept },
			]);
		});
	});

	// Catches: another command of the agent (a login) that ran before the click on Resume
	// erasing the session id, so the next restart does not know the resumed conversation.
	it("keeps the offered session id when the agent ran another command before the resume", async () => {
		await testInScope(async () => {
			disk.repos[REPO].workspaces.main.savedTerminals = [saved("a", { agentType: "codex" })];
			resumeCommand = "codex resume session-a";
			const client = await startClient();
			await client.open();
			await client.settle();
			const id = client.tab("a");
			client.terminalsStore.update(id, { sessionId: "shell" });
			await client.runs(id, null);
			await client.runs(id, "codex");
			await client.runs(id, null);

			expect(client.acceptResumeOffer(id)).toBe("codex resume session-a");
			const known = [{ tuicSession: "tab-a", agentType: "codex", agentSessionId: "session-a" }];
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals).toMatchObject(known);
			await client.runs(id, "codex");
			await client.snapshot();
			expect(disk.repos[REPO].workspaces.main.savedTerminals).toMatchObject(known);
		});
	});

	// Catches: a restored tab taking the title of its agent instead of the name it was given,
	// or the backend not learning that name, so that a phone or a reload shows another one.
	it.each(["nameIsCustom", "nameFromSpawn"] as const)("keeps a name set by %s after a restart", async (flag) => {
		await testInScope(async () => {
			const before = await startClient();
			await before.open();
			before.terminalsStore.update(before.tab("a"), { name: "C main", [flag]: true });
			await before.snapshot();

			const after = await startClient();
			await after.open();
			const title = (name: string) => {
				const tab = after.terminalsStore.get(after.tab(name))!;
				return [tab.name, after.shouldApplyOscTitle({ ...tab, intentTabTitle: true })];
			};
			expect(title("a")).toEqual(["C main", false]);
			expect(title("b")).toEqual(["b", true]);
			const sent: unknown[] = [];
			registerTauriCommand("set_session_name", (args) => void sent.push(args));
			after.terminalsStore.setSessionId(after.tab("a"), "pty-a");
			after.terminalsStore.setSessionId(after.tab("b"), "pty-b");
			await vi.waitFor(() =>
				expect(sent).toEqual([
					flag === "nameIsCustom"
						? { sessionId: "pty-a", name: "C main", isCustom: true }
						: { sessionId: "pty-a", name: "C main", isCustom: false, fromSpawn: true },
				]),
			);
			after.handleIntentEvent({
				terminalId: after.tab("a"),
				text: "Reading",
				title: "Reading",
				globalEnabled: true,
				perAgentEnabled: true,
			});
			expect(title("a")[0]).toBe(flag === "nameIsCustom" ? "C main" : "Reading");
		});
	});

	// Catches: a tab the user closed returning after a restart, or in the same run.
	it("drops the record of a closed tab only", async () => {
		await testInScope(async () => {
			const client = await startClient();
			await client.open();
			for (const [name, left] of [
				["a", ["tab-b"]],
				["b", []],
			] as const) {
				const id = client.tab(name);
				client.forgetSavedTerminal(id);
				client.repositoriesStore.removeTerminalFromWorkspace(REPO, "main", id);
				client.terminalsStore.remove(id);
				await client.snapshot();
				expect(onDisk().map(([tab]) => tab)).toEqual(left);
			}
			await client.open();
			expect(client.terminalsStore.getCount()).toBe(0);
		});
	});
});
