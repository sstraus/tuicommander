import { createEffect } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import { listen as tauriListen } from "@tauri-apps/api/event";
import type { BranchPrStatus } from "../../types";
import { testInScope, testInScopeAsync } from "../helpers/store";
import { mockInvoke } from "../mocks/tauri";

const remoteRpc = vi.fn();
const mockListen = tauriListen as ReturnType<typeof vi.fn>;

const listenHandlers = new Map<string, ((event: { payload: unknown }) => void)[]>();

function emitEvent(event: string, payload: unknown): void {
	const handlers = listenHandlers.get(event);
	if (handlers) {
		for (const h of handlers) h({ payload });
	}
}

describe("githubStore", () => {
	let store: typeof import("../../stores/github").githubStore;

	const mockGetPaths = vi.fn<() => string[]>(() => ["/repo1"]);
	const mockSetIssueFilter = vi.fn();

	beforeEach(async () => {
		vi.resetModules();
		vi.useFakeTimers();
		listenHandlers.clear();
		mockInvoke.mockReset();
		mockGetPaths.mockReturnValue(["/repo1"]);

		mockListen.mockImplementation((event: string, handler: (event: { payload: unknown }) => void) => {
			if (!listenHandlers.has(event)) listenHandlers.set(event, []);
			listenHandlers.get(event)!.push(handler);
			return Promise.resolve(vi.fn());
		});

		vi.doMock("../../stores/repositories", () => ({
			repositoriesStore: {
				getPaths: mockGetPaths,
				getActivePaths: mockGetPaths,
				get: () => ({ displayName: "Repo" }),
			},
		}));

		mockSetIssueFilter.mockReset();
		vi.doMock("../../stores/settings", () => ({
			settingsStore: {
				state: { issueFilter: "assigned" },
				setIssueFilter: mockSetIssueFilter,
			},
		}));

		remoteRpc.mockReset().mockResolvedValue(undefined);
		vi.doMock("../../transport", async (importOriginal) => ({
			...(await importOriginal<typeof import("../../transport")>()),
			rpc: remoteRpc,
		}));
		mockInvoke.mockResolvedValue(undefined);
		store = (await import("../../stores/github")).githubStore;
	});

	afterEach(() => {
		vi.useRealTimers();
	});

	it("rejects colliding local PR paths and routes remote notices once without local automation", async () => {
		const runtime = await import("../../transportRuntime");
		runtime.setRemoteBaseUrlLookup(() => "http://daemon");
		const notifications = (await import("../../stores/prNotifications")).prNotificationsStore;
		const terminal = vi.fn();
		store.setOnPrTerminal(terminal);
		store.startPolling();
		const transition = {
			type: "merged",
			repo_path: "/repo1",
			branch: "feature/x",
			pr_number: 42,
			title: "Remote PR",
			__tuic_origin: { connection: "mint", name: "Mint" },
		};
		emitEvent("github-transition", transition);
		expect(remoteRpc).not.toHaveBeenCalled();
		expect(notifications.state.notifications).toHaveLength(0);
		runtime.setRepoConnectionLookup(() => "mint");
		remoteRpc.mockResolvedValue([makePrStatus()]);
		emitEvent("github-transition", transition);
		await Promise.resolve();
		await Promise.resolve();
		emitEvent("github-transition", transition);
		await Promise.resolve();
		expect(remoteRpc).toHaveBeenCalledTimes(1);
		expect(remoteRpc).toHaveBeenCalledWith("get_repo_pr_statuses", { path: "/repo1" }, "mint");
		expect(notifications.state.notifications).toHaveLength(1);
		expect(notifications.state.notifications[0]).toMatchObject({ connectionId: "mint", title: "[Mint] Remote PR" });
		expect(terminal).not.toHaveBeenCalled();
		emitEvent("github-pr-update", { repo_path: "/repo1", statuses: [] });
		expect(store.getPrStatus("/repo1", "feature/x")?.number).toBe(42);
		store.stopPolling();
	});

	// Catches: a remote settings failure suppressing local poller startup or local sidebar event adoption.
	it("local GitHub monitoring and sidebar data survive a remote settings read failure", async () => {
		const runtime = await import("../../transportRuntime");
		const { repoSettingsStore } = await import("../../stores/repoSettings");
		const { createSettingsRefreshCoordinator, settingsRefresh } = await import("../../services/settingsRefresh");
		const { appLogger } = await import("../../stores/appLogger");
		const debug = vi.spyOn(appLogger, "debug").mockImplementation(() => {});
		const warn = vi.spyOn(appLogger, "warn").mockImplementation(() => {});
		const coordinator = createSettingsRefreshCoordinator(async () => () => {});
		const register = vi
			.spyOn(settingsRefresh, "register")
			.mockImplementation((reader) => (reader.section === "repo_local" ? coordinator.register(reader) : () => {}));
		mockGetPaths.mockReturnValue(["/repo1", "/remote"]);
		runtime.setRepoConnectionLookup((path) => (path === "/remote" ? "offline" : undefined));
		runtime.setRemoteBaseUrlLookup(() => undefined);
		mockInvoke.mockResolvedValue(null);
		remoteRpc.mockResolvedValue(null);
		await repoSettingsStore.loadLocalConfig("/repo1");
		await repoSettingsStore.loadLocalConfig("/remote");
		remoteRpc.mockRejectedValue(new Error("Remote connection offline not connected"));
		const stopSettings = repoSettingsStore.startRemoteSync();
		try {
			await vi.advanceTimersByTimeAsync(0);
			expect(remoteRpc).toHaveBeenCalledWith("load_repo_local_config", { repoPath: "/remote" }, "offline");
			expect(debug.mock.calls.length + warn.mock.calls.length).toBeGreaterThan(0);
			store.startPolling();
			expect(mockInvoke).toHaveBeenCalledWith("github_start_polling", {
				paths: ["/repo1"],
				issueFilter: "assigned",
				prHideDrafts: undefined,
			});
			expect(remoteRpc.mock.calls.some(([command]) => command === "github_start_polling")).toBe(false);
			emitEvent("github-pr-update", { repo_path: "/repo1", statuses: [makePrStatus()] });
			emitEvent("github-issues-update", {
				repo_path: "/repo1",
				issues: [{ number: 1, title: "Local issue", state: "OPEN" }],
			});
			expect(store.getPrStatus("/repo1", "feature/x")?.number).toBe(42);
			expect(store.getRepoIssues("/repo1")).toMatchObject([{ number: 1, title: "Local issue" }]);
		} finally {
			stopSettings();
			store.stopPolling();
			register.mockRestore();
			debug.mockRestore();
			warn.mockRestore();
		}
	});

	function makePrStatus(overrides: Partial<BranchPrStatus> = {}): BranchPrStatus {
		return {
			branch: "feature/x",
			number: 42,
			title: "Add feature",
			state: "OPEN",
			url: "https://github.com/org/repo/pull/42",
			additions: 10,
			deletions: 5,
			checks: { passed: 2, failed: 0, pending: 0, total: 2 },
			check_details: [
				{ context: "build", state: "SUCCESS", html_url: "https://github.com/org/repo/runs/1" },
				{ context: "test", state: "SUCCESS", html_url: "https://github.com/org/repo/runs/2" },
			],
			author: "alice",
			commits: 3,
			mergeable: "MERGEABLE",
			conflict_state: "clear" as const,
			merge_state_status: "CLEAN",
			review_decision: "",
			viewer_did_approve: false,
			labels: [],
			is_draft: false,
			base_ref_name: "main",
			is_cross_repository: false,
			head_ref_oid: "abc1234",
			created_at: "2026-01-15T10:00:00Z",
			updated_at: "2026-01-15T12:00:00Z",
			merge_state_label: { label: "Ready to merge", css_class: "clean" },
			review_state_label: null,
			merge_commit_allowed: true,
			squash_merge_allowed: true,
			rebase_merge_allowed: true,
			unresolved_threads: 0,
			unresolved_threads_truncated: false,
			...overrides,
		};
	}

	describe("initialization", () => {
		it("starts with empty repos state", () => {
			testInScope(() => {
				expect(store.state.repos).toEqual({});
			});
		});
	});

	describe("updateRepoData()", () => {
		it("sets branch PR data for a repo", () => {
			testInScope(() => {
				const prData = [makePrStatus()];
				store.updateRepoData("/repo1", prData);

				expect(store.state.repos["/repo1"]).toBeDefined();
				expect(store.state.repos["/repo1"].branches["feature/x"]).toBeDefined();
				expect(store.state.repos["/repo1"].branches["feature/x"].number).toBe(42);
			});
		});

		it("handles multiple branches in one repo", () => {
			testInScope(() => {
				const prData = [
					makePrStatus({ branch: "feature/x", number: 42 }),
					makePrStatus({ branch: "fix/y", number: 43 }),
				];
				store.updateRepoData("/repo1", prData);

				expect(Object.keys(store.state.repos["/repo1"].branches)).toHaveLength(2);
				expect(store.state.repos["/repo1"].branches["feature/x"].number).toBe(42);
				expect(store.state.repos["/repo1"].branches["fix/y"].number).toBe(43);
			});
		});

		/**
		 * The poller re-sends every branch on every cycle, and each PR arrives as
		 * a fresh object from IPC deserialization. Installing it wholesale gave
		 * every nested field a new identity, so every subscriber of every branch
		 * woke on every poll even when nothing about that PR had changed.
		 */
		it("leaves an unchanged PR's identity alone across polls", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x", number: 42 })]);
				const before = store.state.repos["/repo1"].branches["feature/x"];
				const beforeChecks = before.check_details;

				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x", number: 42 })]);
				const after = store.state.repos["/repo1"].branches["feature/x"];
				expect(after).toBe(before);
				expect(after.check_details).toBe(beforeChecks);
			});
		});

		it("still applies a PR that really changed", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x", number: 42, title: "Old title" })]);
				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x", number: 42, title: "New title" })]);
				expect(store.state.repos["/repo1"].branches["feature/x"].title).toBe("New title");
			});
		});

		it("does not wake a branch subscriber when its PR did not change", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [
					makePrStatus({ branch: "feature/x", number: 42 }),
					makePrStatus({ branch: "fix/y", number: 43 }),
				]);
				let runs = 0;
				createEffect(() => {
					store.state.repos["/repo1"].branches["feature/x"]?.title;
					runs++;
				});
				const baseline = runs;

				// Only the other branch moves.
				store.updateRepoData("/repo1", [
					makePrStatus({ branch: "feature/x", number: 42 }),
					makePrStatus({ branch: "fix/y", number: 43, title: "Changed" }),
				]);
				expect(runs).toBe(baseline);
			});
		});

		it("removes stale branches no longer in poll results", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x" }), makePrStatus({ branch: "feature/y" })]);
				expect(store.state.repos["/repo1"].branches["feature/x"]).toBeDefined();
				expect(store.state.repos["/repo1"].branches["feature/y"]).toBeDefined();

				store.updateRepoData("/repo1", [makePrStatus({ branch: "feature/x" })]);
				expect(store.state.repos["/repo1"].branches["feature/x"]).toBeDefined();
				expect(store.state.repos["/repo1"].branches["feature/y"]).toBeUndefined();
			});
		});

		it("updates lastPolled timestamp", () => {
			testInScope(() => {
				const before = Date.now();
				store.updateRepoData("/repo1", [makePrStatus()]);
				const after = Date.now();

				expect(store.state.repos["/repo1"].lastPolled).toBeGreaterThanOrEqual(before);
				expect(store.state.repos["/repo1"].lastPolled).toBeLessThanOrEqual(after);
			});
		});
	});

	describe("pollRemoteStatus() for a worktree checkout", () => {
		const status = { ahead: 1, behind: 2 };

		// Catches: a removed worktree keeping its checkoutStatus key, so every github-pr-update
		// re-polls it forever (and keeps showing its stale ahead/behind).
		it("forgets a checkout whose status can no longer be read", async () => {
			await testInScopeAsync(async () => {
				mockInvoke.mockResolvedValueOnce(status);
				await store.pollRemoteStatus("/repo1__wt/feat");
				expect(store.getRemoteStatus("/repo1__wt/feat")).toEqual(status);

				mockInvoke.mockRejectedValueOnce(new Error("no such worktree"));
				await store.pollRemoteStatus("/repo1__wt/feat");
				expect(store.getRemoteStatus("/repo1__wt/feat")).toBeNull();
			});
		});
	});

	describe("getCheckSummary()", () => {
		it("returns check summary for known branch", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus({ checks: { passed: 3, failed: 1, pending: 2, total: 6 } })]);

				const summary = store.getCheckSummary("/repo1", "feature/x");
				expect(summary).toEqual({ passed: 3, failed: 1, pending: 2, total: 6 });
			});
		});

		it("returns null for unknown repo", () => {
			testInScope(() => {
				expect(store.getCheckSummary("/unknown", "feature/x")).toBeNull();
			});
		});

		it("returns null for unknown branch", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus()]);
				expect(store.getCheckSummary("/repo1", "nonexistent")).toBeNull();
			});
		});
	});

	describe("getPrStatus()", () => {
		it("returns PR status for known branch", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus()]);

				const pr = store.getPrStatus("/repo1", "feature/x");
				expect(pr).not.toBeNull();
				expect(pr!.number).toBe(42);
				expect(pr!.title).toBe("Add feature");
				expect(pr!.state).toBe("OPEN");
				expect(pr!.url).toBe("https://github.com/org/repo/pull/42");
			});
		});

		it("returns null for unknown branches", () => {
			testInScope(() => {
				expect(store.getPrStatus("/unknown", "feature/x")).toBeNull();
			});
		});
	});

	describe("getCheckDetails()", () => {
		it("returns check details for known branch", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [makePrStatus()]);

				const details = store.getCheckDetails("/repo1", "feature/x");
				expect(details).toHaveLength(2);
				expect(details[0].context).toBe("build");
				expect(details[1].context).toBe("test");
			});
		});

		it("returns empty array for unknown branch", () => {
			testInScope(() => {
				expect(store.getCheckDetails("/unknown", "feature/x")).toEqual([]);
			});
		});
	});

	describe("loadCheckDetails()", () => {
		it("carries html_url from get_ci_checks through to CheckDetail (story 096-2ac0)", async () => {
			await testInScopeAsync(async () => {
				store.updateRepoData("/repo1", [makePrStatus()]);
				mockInvoke.mockImplementation((cmd: string) =>
					cmd === "get_ci_checks"
						? Promise.resolve([
								{ name: "build", status: "completed", conclusion: "success", html_url: "https://ci.example/build/1" },
								// A provider with no URL — must map to "" so the row stays inert.
								{ name: "legacy", status: "completed", conclusion: "success", html_url: "" },
							])
						: Promise.resolve(undefined),
				);

				await store.loadCheckDetails("/repo1", "feature/x", 42);

				const details = store.getCheckDetails("/repo1", "feature/x");
				expect(details).toHaveLength(2);
				expect(details[0]).toEqual({ context: "build", state: "success", html_url: "https://ci.example/build/1" });
				expect(details[1].html_url).toBe("");
			});
		});
	});

	describe("getBranchPrData()", () => {
		it("returns full BranchPrStatus for known branch", () => {
			testInScope(() => {
				const pr = makePrStatus();
				store.updateRepoData("/repo1", [pr]);

				const data = store.getBranchPrData("/repo1", "feature/x");
				expect(data).not.toBeNull();
				expect(data!.author).toBe("alice");
				expect(data!.commits).toBe(3);
				expect(data!.additions).toBe(10);
				expect(data!.deletions).toBe(5);
			});
		});

		it("returns null for unknown branch", () => {
			testInScope(() => {
				expect(store.getBranchPrData("/repo1", "no-branch")).toBeNull();
			});
		});
	});

	describe("event-driven polling", () => {
		it("startPolling invokes github_start_polling with paths and issue filter", async () => {
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				expect(mockInvoke).toHaveBeenCalledWith("github_start_polling", {
					paths: ["/repo1"],
					issueFilter: "assigned",
				});
				store.stopPolling();
			});
		});

		it("stopPolling invokes github_stop_polling", async () => {
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);
				store.stopPolling();

				expect(mockInvoke).toHaveBeenCalledWith("github_stop_polling");
			});
		});

		it("pollRepo invokes github_poll_repo with path", async () => {
			await testInScopeAsync(async () => {
				store.pollRepo("/repo1");
				await vi.advanceTimersByTimeAsync(0);

				expect(mockInvoke).toHaveBeenCalledWith("github_poll_repo", { path: "/repo1" });
			});
		});

		it("updates store when github-pr-update event fires", async () => {
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				const prStatus = makePrStatus({ branch: "main", number: 7 });
				emitEvent("github-pr-update", { repo_path: "/repo1", statuses: [prStatus] });

				const data = store.getBranchPrData("/repo1", "main");
				expect(data).not.toBeNull();
				expect(data!.number).toBe(7);

				store.stopPolling();
			});
		});

		it("updates issues when github-issues-update event fires", async () => {
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				emitEvent("github-issues-update", {
					repo_path: "/repo1",
					issues: [{ number: 1, title: "Bug", state: "OPEN" }],
				});

				const issues = store.getRepoIssues("/repo1");
				expect(issues).toHaveLength(1);
				expect(issues[0].title).toBe("Bug");

				store.stopPolling();
			});
		});

		it("keeps the row object of an issue a later poll only updates", async () => {
			// catches: a poll that replaces every issue, remounting the expanded one and its reply draft
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);
				const issue = { number: 1, title: "Bug", state: "OPEN", comments_count: 0 };
				emitEvent("github-issues-update", { repo_path: "/repo1", issues: [issue, { ...issue, number: 2 }] });
				const before = store.getRepoIssues("/repo1")[0];

				emitEvent("github-issues-update", {
					repo_path: "/repo1",
					issues: [
						{ ...issue, comments_count: 3 },
						{ ...issue, number: 2 },
					],
				});

				const after = store.getRepoIssues("/repo1");
				expect(after[0]).toBe(before);
				expect(after[0].comments_count).toBe(3);
				store.stopPolling();
			});
		});

		it("sends an OS notification for a ready transition of a known PR", async () => {
			// Production path: github-transition event -> store -> native notice.
			const notify = vi.fn();
			vi.doMock("../../services/prNativeNotifications", () => ({ notifyPrTransition: notify }));
			vi.resetModules();
			const s = (await import("../../stores/github")).githubStore;
			await testInScopeAsync(async () => {
				s.updateRepoData("/repo1", [makePrStatus()]);
				s.startPolling();
				await vi.advanceTimersByTimeAsync(0);
				emitEvent("github-transition", {
					type: "ready",
					repo_path: "/repo1",
					branch: "feature/x",
					pr_number: 42,
					title: "Add feature",
				});
				expect(notify).toHaveBeenCalledWith(
					expect.objectContaining({
						prNumber: 42,
						title: "Add feature",
						type: "ready",
						url: "https://github.com/org/repo/pull/42",
					}),
				);
				s.stopPolling();
			});
		});

		it("fires prTerminal callback on merged transition event", async () => {
			await testInScopeAsync(async () => {
				const cb = vi.fn();
				store.setOnPrTerminal(cb);
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				emitEvent("github-transition", {
					type: "merged",
					repo_path: "/repo1",
					branch: "feature/x",
					pr_number: 42,
					title: "Add feature",
				});

				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42, "merged");
				store.setOnPrTerminal(null);
				store.stopPolling();
			});
		});

		it("fires ciFailed callback on ci_failed transition event", async () => {
			await testInScopeAsync(async () => {
				const cb = vi.fn();
				store.setOnCiFailed(cb);
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				emitEvent("github-transition", {
					type: "ci_failed",
					repo_path: "/repo1",
					branch: "feature/x",
					pr_number: 42,
					title: "Add feature",
				});

				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42);
				store.setOnCiFailed(null);
				store.stopPolling();
			});
		});

		it("fires ciRecovered callback on ci_recovered transition event", async () => {
			await testInScopeAsync(async () => {
				const cb = vi.fn();
				store.setOnCiRecovered(cb);
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				emitEvent("github-transition", {
					type: "ci_recovered",
					repo_path: "/repo1",
					branch: "feature/x",
					pr_number: 42,
					title: "Add feature",
				});

				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42);
				store.setOnCiRecovered(null);
				store.stopPolling();
			});
		});

		it("fires conflict callback on blocked transition event", async () => {
			await testInScopeAsync(async () => {
				const cb = vi.fn();
				store.setOnConflict(cb);
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				emitEvent("github-transition", {
					type: "blocked",
					repo_path: "/repo1",
					branch: "feature/x",
					pr_number: 42,
					title: "Add feature",
				});

				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42);
				store.setOnConflict(null);
				store.stopPolling();
			});
		});

		it("triggerConflictHeal fires the registered conflict callback on demand", () => {
			testInScope(() => {
				const cb = vi.fn();
				store.setOnConflict(cb);
				store.triggerConflictHeal("/repo1", "feature/x", 42);
				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42);
				store.setOnConflict(null);
			});
		});

		it("triggerConflictHeal is a no-op when no conflict callback is registered", () => {
			testInScope(() => {
				store.setOnConflict(null);
				expect(() => store.triggerConflictHeal("/repo1", "feature/x", 42)).not.toThrow();
			});
		});

		it("triggerCiHeal fires the registered ciFailed callback on demand", () => {
			testInScope(() => {
				const cb = vi.fn();
				store.setOnCiFailed(cb);
				store.triggerCiHeal("/repo1", "feature/x", 42);
				expect(cb).toHaveBeenCalledWith("/repo1", "feature/x", 42);
				store.setOnCiFailed(null);
			});
		});

		it("triggerCiHeal is a no-op when no ciFailed callback is registered", () => {
			testInScope(() => {
				store.setOnCiFailed(null);
				expect(() => store.triggerCiHeal("/repo1", "feature/x", 42)).not.toThrow();
			});
		});

		it("forwards visibility changes to Rust poller", async () => {
			await testInScopeAsync(async () => {
				store.startPolling();
				await vi.advanceTimersByTimeAsync(0);

				Object.defineProperty(document, "hidden", { value: true, writable: true, configurable: true });
				document.dispatchEvent(new Event("visibilitychange"));
				await vi.advanceTimersByTimeAsync(0);

				expect(mockInvoke).toHaveBeenCalledWith("github_set_visibility", { visible: false });

				Object.defineProperty(document, "hidden", { value: false, writable: true, configurable: true });
				document.dispatchEvent(new Event("visibilitychange"));
				await vi.advanceTimersByTimeAsync(0);

				expect(mockInvoke).toHaveBeenCalledWith("github_set_visibility", { visible: true });

				store.stopPolling();
			});
		});
	});

	describe("getRemoteOnlyPrs()", () => {
		it("returns open PRs whose branch is not in the provided local branches set", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [
					makePrStatus({ branch: "local-branch", state: "OPEN" }),
					makePrStatus({ branch: "remote-only-a", state: "OPEN", number: 1 }),
					makePrStatus({ branch: "remote-only-b", state: "OPEN", number: 2 }),
				]);

				const result = store.getRemoteOnlyPrs("/repo1", new Set(["local-branch"]));

				expect(result).toHaveLength(2);
				expect(result.map((p) => p.branch)).toEqual(expect.arrayContaining(["remote-only-a", "remote-only-b"]));
			});
		});

		it("excludes merged and closed PRs", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [
					makePrStatus({ branch: "merged-remote", state: "MERGED", number: 1 }),
					makePrStatus({ branch: "closed-remote", state: "CLOSED", number: 2 }),
					makePrStatus({ branch: "open-remote", state: "OPEN", number: 3 }),
				]);

				const result = store.getRemoteOnlyPrs("/repo1", new Set([]));

				expect(result).toHaveLength(1);
				expect(result[0].branch).toBe("open-remote");
			});
		});

		it("returns empty array when all PRs have local branches", () => {
			testInScope(() => {
				store.updateRepoData("/repo1", [
					makePrStatus({ branch: "branch-a", state: "OPEN" }),
					makePrStatus({ branch: "branch-b", state: "OPEN", number: 2 }),
				]);

				const result = store.getRemoteOnlyPrs("/repo1", new Set(["branch-a", "branch-b"]));

				expect(result).toHaveLength(0);
			});
		});

		it("returns empty array for unknown repo", () => {
			testInScope(() => {
				const result = store.getRemoteOnlyPrs("/unknown-repo", new Set([]));
				expect(result).toHaveLength(0);
			});
		});
	});

	describe("setIssueFilter()", () => {
		it("delegates to settingsStore.setIssueFilter and invokes Rust command", async () => {
			await testInScopeAsync(async () => {
				store.setIssueFilter("created");
				await vi.advanceTimersByTimeAsync(0);

				expect(mockSetIssueFilter).toHaveBeenCalledWith("created");
				expect(mockInvoke).toHaveBeenCalledWith("github_set_issue_filter", { filter: "created" });
			});
		});
	});
});
