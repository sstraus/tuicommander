import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { createSignal, Show, Suspense } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockInvoke } from "../mocks/tauri";

/** Deliver a backend event to every listener the code under test registered. */
const mockEmit = (name: string, payload: unknown) => {
	for (const [event, handler] of vi.mocked(tauriListen).mock.calls)
		if (event === name) (handler as (e: { payload: unknown }) => void)({ payload });
};

// Use vi.hoisted so these are available to vi.mock factories (which are hoisted)
const {
	mockGitHubStatus,
	mockGitHubRefresh,
	mockGetActive,
	mockGetBranchPrData,
	mockIsGitRepo,
	mockTerminalGetActive,
	mockGetAllReposOrdered,
	mockGetConnections,
} = vi.hoisted(() => ({
	mockGitHubStatus: vi.fn<() => unknown>(() => null),
	mockGitHubRefresh: vi.fn(),
	mockGetActive: vi.fn<() => unknown>(() => null),
	mockGetBranchPrData: vi.fn<() => unknown>(() => null),
	mockIsGitRepo: vi.fn<() => boolean>(() => true),
	mockTerminalGetActive: vi.fn<() => unknown>(() => null),
	mockGetAllReposOrdered: vi.fn<() => unknown[]>(() => []),
	mockGetConnections: vi.fn<() => Record<string, unknown>>(() => ({})),
}));

vi.mock("../../hooks/useGitHub", () => ({
	useGitHub: () => ({
		status: mockGitHubStatus,
		loading: () => false,
		error: () => null,
		refresh: mockGitHubRefresh,
		startPolling: vi.fn(),
		stopPolling: vi.fn(),
	}),
}));

vi.mock("../../stores/repositories", () => ({
	resolveRepoPathFor: (path: string) => path,
	repositoriesStore: {
		getActive: mockGetActive,
		get: vi.fn(() => undefined),
		getGroupForRepo: vi.fn(() => undefined),
		getRevision: vi.fn(() => 0),
		getAllReposOrdered: mockGetAllReposOrdered,
		isGitRepo: mockIsGitRepo,
		workspaceIdOnBranch: vi.fn(() => undefined),
		state: { repositories: {} },
	},
}));

vi.mock("../../stores/terminals", async (importOriginal) => {
	const actual = await importOriginal<typeof import("../../stores/terminals")>();
	return {
		...actual,
		terminalsStore: {
			...actual.terminalsStore,
			getActive: mockTerminalGetActive,
		},
	};
});

vi.mock("../../stores/remoteConnections", () => ({
	remoteConnectionsStore: {
		getConnections: mockGetConnections,
	},
}));

vi.mock("../../stores/repoSettings", () => ({
	repoSettingsStore: {
		get: vi.fn(() => undefined),
	},
}));

vi.mock("../../hooks/useRepository", () => ({
	useRepository: () => ({
		renameBranch: vi.fn().mockResolvedValue(undefined),
	}),
}));

vi.mock("../../stores/github", () => ({
	githubStore: {
		getBranchPrData: mockGetBranchPrData,
		// getPrStatus is used by mergedPrGrace utility — share the same mock so tests
		// that set mockGetBranchPrData automatically drive both the StatusBar PR badge
		// (via activePrStatus → getPrStatus) and the PR tab (via getBranchPrData)
		getPrStatus: mockGetBranchPrData,
		getCheckSummary: vi.fn(() => null),
		getCheckDetails: vi.fn(() => []),
		loadCheckDetails: vi.fn().mockResolvedValue(undefined),
		state: { viewerLogin: null },
	},
}));

const { mockDictationState } = vi.hoisted(() => ({
	mockDictationState: {
		enabled: false,
		recording: false,
		processing: false,
		loading: false,
		hotkey: "F8",
	},
}));

vi.mock("../../stores/dictation", () => ({
	dictationStore: {
		state: mockDictationState,
	},
}));

const { mockLastActivityAt } = vi.hoisted(() => ({
	mockLastActivityAt: vi.fn<() => number>(() => 0),
}));

vi.mock("../../stores/userActivity", () => ({
	userActivityStore: {
		lastActivityAt: mockLastActivityAt,
	},
}));

vi.mock("../../services/egoCli", () => ({ egoCli: { providers: vi.fn() } }));

import type { AgentType } from "../../agents";
import { SetupChecklist } from "../../components/AIChatPanel/SetupChecklist";
import { StatusBar } from "../../components/StatusBar/StatusBar";
import { destroyAgentUsage, formatAgentUsage, initAgentUsage } from "../../features/agentUsage";
import { aiChatPanelAdapter } from "../../panelAdapters/aiChat";
import { registerPanel, togglePanel } from "../../panelRouter";
import { egoCli } from "../../services/egoCli";
import { acpStore } from "../../stores/acp";
import { activityStore } from "../../stores/activityStore";
import { providerQuotaStore, type QuotaView } from "../../stores/providerQuota";
import { prTabStore } from "../../stores/prTab";
import { settingsStore } from "../../stores/settings";
import { statusBarTicker } from "../../stores/statusBarTicker";
import { terminalsStore } from "../../stores/terminals";
import { uiStore } from "../../stores/ui";
import type { EgoProviders } from "../../types/ego";

/** Build a mock BranchPrStatus for testing */
function makePrData(overrides: Record<string, unknown> = {}) {
	return {
		branch: "main",
		number: 42,
		title: "Fix bug",
		state: "OPEN",
		url: "https://github.com/test/pr/42",
		additions: 10,
		deletions: 5,
		checks: { passed: 3, failed: 0, pending: 0, total: 3 },
		check_details: [],
		author: "alice",
		commits: 1,
		mergeable: "MERGEABLE",
		merge_state_status: "CLEAN",
		review_decision: "APPROVED",
		labels: [],
		is_draft: false,
		base_ref_name: "main",
		head_ref_oid: "abc1234",
		created_at: "2025-01-01T00:00:00Z",
		updated_at: "2025-01-02T00:00:00Z",
		merge_readiness: null,
		...overrides,
	};
}

/** Find the CI badge wrapper span (the one with the onClick handler) */
function findCiBadgeWrapper(container: HTMLElement): HTMLElement {
	const badges = container.querySelectorAll(".githubStatus [data-testid='status-badge']");
	const ciBadgeEl = Array.from(badges).find((b) => b.textContent?.includes("CI"));
	if (!ciBadgeEl?.parentElement) throw new Error("CI badge wrapper not found");
	return ciBadgeEl.parentElement;
}

/** Find a toggle button by its title text */
function findToggleByTitle(container: HTMLElement, titlePart: string): HTMLElement | null {
	const buttons = container.querySelectorAll("button[title]");
	return (Array.from(buttons).find((b) => b.getAttribute("title")?.includes(titlePart)) as HTMLElement) ?? null;
}

describe("StatusBar", () => {
	const defaultProps = {
		fontSize: 14,
		defaultFontSize: 14,
		statusInfo: "Ready",
		onToggleDiff: vi.fn(),
		onToggleMarkdown: vi.fn(),
		onDictationStart: vi.fn(),
		onDictationStop: vi.fn(),
	};

	beforeEach(async () => {
		vi.useFakeTimers();
		vi.clearAllMocks();
		mockInvoke.mockImplementation(async (command: string) =>
			command === "get_working_tree_status" ? { staged: [], unstaged: [], untracked: [] } : undefined,
		);
		await uiStore.hydrate();
		await activityStore.hydrate();
		mockGitHubStatus.mockReturnValue(null);
		mockGetActive.mockReturnValue(null);
		mockTerminalGetActive.mockReturnValue(null);
		mockGetBranchPrData.mockReturnValue(null);
		statusBarTicker.clear();
		mockDictationState.enabled = false;
		mockDictationState.recording = false;
		mockDictationState.processing = false;
		mockDictationState.loading = false;
		mockLastActivityAt.mockReturnValue(0);
		mockIsGitRepo.mockReturnValue(true);
		mockGetAllReposOrdered.mockReturnValue([]);
		mockGetConnections.mockReturnValue({});
		acpStore.reset();
		uiStore.setAiChatPanelVisible(false);
	});

	afterEach(() => {
		statusBarTicker.clear();
		uiStore._testCancelPendingSave();
		vi.useRealTimers();
	});

	// Catches: the setup resource suspending Chat's outer boundary after its status-bar button is clicked.
	it("opens Chat from the status bar while its provider check is pending, including close and reopen", async () => {
		vi.useRealTimers();
		let rejectProviders!: (reason: Error) => void;
		const pending = new Promise<EgoProviders>((_resolve, reject) => {
			rejectProviders = reject;
		});
		vi.mocked(egoCli.providers).mockReturnValue(pending);
		registerPanel(aiChatPanelAdapter);
		// Keep the real outer Suspense ownership used by both Chat hosts, without starting an ACP session.
		const view = render(() => (
			<>
				<StatusBar {...defaultProps} onToggleAiChat={() => togglePanel("ai-chat")} />
				<Show when={uiStore.state.aiChatPanelVisible}>
					<Suspense>
						<section aria-label="AI Chat">
							<SetupChecklist active executable="/configured/ego" configureEgo={() => {}} />
						</section>
					</Suspense>
				</Show>
			</>
		));
		const button = findToggleByTitle(view.container, "AI Chat");
		expect(button).not.toBeNull();
		expect(view.queryByRole("region", { name: "AI Chat" })).toBeNull();
		fireEvent.click(button!);
		await waitFor(() => expect(view.getByRole("region", { name: "AI Chat" })).toBeVisible());
		expect(view.getByRole("status")).toHaveTextContent("Checking providers…");
		expect(egoCli.providers).toHaveBeenCalledWith(false);

		fireEvent.click(button!);
		expect(view.queryByRole("region", { name: "AI Chat" })).toBeNull();
		fireEvent.click(button!);
		await waitFor(() => expect(view.getByRole("region", { name: "AI Chat" })).toBeVisible());
		expect(view.getByRole("status")).toHaveTextContent("Checking providers…");

		rejectProviders(new Error("Provider query unavailable"));
		await waitFor(() => expect(view.queryByRole("status")).toBeNull());
		expect(view.getByRole("region", { name: "AI Chat" })).toBeVisible();
		expect(view.getAllByRole("listitem")[0]).toHaveTextContent("Configured at /configured/ego");
		uiStore.setAiChatPanelVisible(false);
	});

	it("shows pending ACP permission and elicitation counts on the hidden AI Chat toggle, then clears on settlement", () => {
		vi.spyOn(settingsStore, "isAiChatEnabled").mockReturnValue(true);
		acpStore.applySnapshot({
			connectionId: "connection-1",
			generation: 1,
			state: "ready",
			agentInfo: null,
			capabilities: null,
			attachments: [],
			earliestSequence: 1,
			latestSequence: 1,
			settlement: null,
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const toggle = findToggleByTitle(container, "AI Chat");
		expect(toggle?.textContent).not.toContain("1");

		acpStore.applyInteractions("connection-1", [
			{
				kind: "permission",
				requestId: "permission-1",
				sessionId: "session-1",
				request: { sessionId: "session-1", title: "Permission", options: [] },
			},
			{
				kind: "elicitation",
				requestId: "elicitation-1",
				sessionId: "session-1",
				request: { sessionId: "session-1", message: "Need a value", mode: "form", requestedSchema: {} },
			},
		]);
		expect(toggle?.textContent).toContain("2");
		uiStore.setAiChatPanelVisible(true);
		expect(toggle?.textContent).not.toContain("2");
		uiStore.setAiChatPanelVisible(false);
		expect(toggle?.textContent).toContain("2");

		acpStore.applyInteractions("connection-1", []);
		expect(toggle?.textContent).not.toContain("2");
	});

	it("renders status info text", () => {
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const statusInfo = container.querySelector(".info");
		expect(statusInfo).not.toBeNull();
		expect(statusInfo!.textContent).toBe("Ready");
	});

	describe("non-modal popups dismiss on an outside press without a backdrop", () => {
		const outsidePress = (onSidebarPress: () => void) => {
			const sidebar = document.createElement("aside");
			sidebar.addEventListener("pointerdown", onSidebarPress);
			document.body.appendChild(sidebar);
			const event = new PointerEvent("pointerdown", { bubbles: true, cancelable: true });
			sidebar.dispatchEvent(event);
			sidebar.remove();
			return event;
		};

		// Catches: an invisible fixed inset:0 backdrop swallows the press (and wheel) meant for the sidebar.
		it("ticker popover closes on an outside pointer press and leaves the event alone", () => {
			statusBarTicker.addMessage({ id: "t:1", pluginId: "t", label: "T", text: "hello", priority: 10, ttlMs: 0 });
			const { container } = render(() => <StatusBar {...defaultProps} />);
			fireEvent.contextMenu(container.querySelector(".tickerMessage")!);
			expect(container.querySelector(".tickerPopover")).not.toBeNull();
			expect(container.querySelector(".tickerOverlay")).toBeNull();

			const onSidebarPress = vi.fn();
			const event = outsidePress(onSidebarPress);

			expect(container.querySelector(".tickerPopover")).toBeNull();
			expect(onSidebarPress).toHaveBeenCalledOnce();
			expect(event.defaultPrevented).toBe(false);
		});

		// Catches: pressing inside the open ticker popover dismisses it before its row handler runs.
		it("ticker popover stays open for a press inside it", () => {
			statusBarTicker.addMessage({ id: "t:1", pluginId: "t", label: "T", text: "hello", priority: 10, ttlMs: 0 });
			const { container } = render(() => <StatusBar {...defaultProps} />);
			fireEvent.contextMenu(container.querySelector(".tickerMessage")!);
			fireEvent.pointerDown(container.querySelector(".tickerPopover")!);
			expect(container.querySelector(".tickerPopover")).not.toBeNull();
		});

		// Catches: an invisible fixed inset:0 backdrop swallows the press (and wheel) meant for the sidebar.
		it("info balloon closes on an outside pointer press and leaves the event alone", () => {
			vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(500);
			vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(100);
			const { container } = render(() => <StatusBar {...defaultProps} statusInfo="A very long status message" />);
			vi.advanceTimersByTime(50);
			fireEvent.click(container.querySelector(".info")!);
			expect(container.querySelector(".infoBalloon")).not.toBeNull();
			expect(container.querySelector(".infoBalloonOverlay")).toBeNull();

			const onSidebarPress = vi.fn();
			const event = outsidePress(onSidebarPress);

			expect(container.querySelector(".infoBalloon")).toBeNull();
			expect(onSidebarPress).toHaveBeenCalledOnce();
			expect(event.defaultPrevented).toBe(false);
			vi.restoreAllMocks();
		});

		// Catches: the toggle trigger counts as an outside press, so closing it by click re-opens it.
		it("info balloon still toggles closed from its own trigger", () => {
			vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(500);
			vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(100);
			const { container } = render(() => <StatusBar {...defaultProps} statusInfo="A very long status message" />);
			vi.advanceTimersByTime(50);
			const trigger = container.querySelector(".info")!;
			fireEvent.click(trigger);
			expect(container.querySelector(".infoBalloon")).not.toBeNull();
			fireEvent.pointerDown(trigger);
			fireEvent.click(trigger);
			expect(container.querySelector(".infoBalloon")).toBeNull();
			vi.restoreAllMocks();
		});
	});

	describe("usage blink boundary", () => {
		// Catches: the badge blinks early, or a priority producer never reaches its critical class.
		it.each(["claude", "codex", "pty"] as const)("%s blinks only from 96 percent", (source) => {
			for (const percentage of [69, 70, 90, 95, 95.9, 96, 100]) {
				mockTerminalGetActive.mockReturnValue({
					agentType: source === "pty" ? "grok" : source,
					sessionId: "blink-session",
					usageLimit: source === "pty" ? { percentage, limitType: "weekly" } : null,
				});
				if (source !== "pty") {
					const priority = formatAgentUsage(
						{
							windows: [
								{
									kind: "weekly",
									label: "7d",
									used_percent: percentage,
									resets_at: null,
									window_seconds: 604800,
									model: null,
								},
							],
							plan: null,
							credits: null,
							account: null,
							observed_at_ms: 1,
							source: "active",
						},
						0,
					)!.priority;
					statusBarTicker.addMessage({
						id: "claude-usage:rate",
						pluginId: "claude-usage",
						label: source === "claude" ? "Claude" : "Codex",
						sessionId: "blink-session",
						text: `5h: ${percentage}%`,
						priority,
						ttlMs: 0,
					});
				}
				const { container, unmount } = render(() => <StatusBar {...defaultProps} />);
				const usage = container.querySelector(".agentUsage");
				expect(usage).not.toBeNull();
				expect(usage!.classList.contains("agentUsageCritical"), `${source} at ${percentage}%`).toBe(percentage >= 96);
				expect(usage!.classList.contains("agentUsageWarning"), `${source} at ${percentage}%`).toBe(
					percentage >= 70 && percentage < 96,
				);
				unmount();
				statusBarTicker.clear();
			}
		});
	});

	// Catches: a tool name (Bash, call_tool, Read) rendered in the agent badge.
	it.each(["Bash", "call_tool", "Read"])("renders no tool name in the agent badge (%s)", (tool) => {
		mockTerminalGetActive.mockReturnValue({ agentType: "claude", sessionId: "s", usageLimit: null, currentTool: tool });
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Claude",
			sessionId: "s",
			text: "7d: 32%",
			priority: 10,
			ttlMs: 0,
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(container.querySelector(".agentBadge")?.textContent?.trim()).toBe("7d: 32%");
		expect(container.querySelector(".agentBadge")?.textContent).not.toContain(tool);
	});

	// End to end: registry views at the IPC boundary, the real quota store, the real usage writer
	// and the real terminals store. Only `invoke` is faked, so a writer/reader drift fails here.
	describe("registry-fed usage badge", () => {
		const tabs: string[] = [];
		const registryView = (sessionId: string, owner: string, provider: string, percent: number): QuotaView => ({
			key: { owner, provider, credential: `/${owner}/${sessionId}` },
			session_ids: [sessionId],
			state: "fresh",
			snapshot: {
				windows: [
					{ kind: "weekly", label: "7d", used_percent: percent, resets_at: null, window_seconds: 604800, model: null },
				],
				plan: null,
				credits: null,
				account: null,
				observed_at_ms: 1,
				source: "passive",
			},
		});
		const open = async (views: QuotaView[], ...agents: [AgentType, string][]) => {
			mockInvoke.mockImplementation(async (command: string) =>
				command === "get_provider_quotas"
					? views
					: command === "get_working_tree_status"
						? { staged: [], unstaged: [], untracked: [] }
						: undefined,
			);
			const ids = agents.map(([agentType, sessionId]) => {
				const id = terminalsStore.add({ sessionId, fontSize: 14, name: agentType, cwd: "/repo", awaitingInput: null });
				terminalsStore.update(id, { agentType });
				tabs.push(id);
				return id;
			});
			terminalsStore.setActive(ids[0]);
			mockTerminalGetActive.mockImplementation(() => {
				const active = terminalsStore.state.activeId;
				return active ? terminalsStore.state.terminals[active] : undefined;
			});
			initAgentUsage();
			await providerQuotaStore.start();
			return ids;
		};
		afterEach(() => {
			destroyAgentUsage();
			providerQuotaStore.stop();
			terminalsStore.setActive(null);
			for (const id of tabs.splice(0)) terminalsStore.remove(id);
		});

		// Catches: the badge filter and the registry writer disagree on the message shape.
		it.each([
			["claude", "claude-code", "anthropic"],
			["codex", "codex-cli", "openai-codex"],
			["ego", "ego", "anthropic"],
			["ego", "ego", "openai-codex"],
		] as const)("a %s tab bound to %s/%s shows its usage in the badge", async (agent, owner, provider) => {
			await open([registryView("bound", owner, provider, 78)], [agent, "bound"]);
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(container.querySelector(".agentBadge .agentUsage")?.textContent?.trim()).toBe("7d: 78%");
			expect(container.querySelector(".tickerArea")?.textContent ?? "").not.toContain("78%");
		});

		// Catches: filtering the overview to the active PTY or hiding credits when there is a window.
		it("shows the unbound account alongside the active account, including its reported credits", async () => {
			const idle = registryView("idle", "codex-cli", "openai-codex", 21);
			idle.session_ids = [];
			idle.snapshot!.credits = "24";
			await open([registryView("active", "claude-code", "anthropic", 78), idle], ["claude", "active"]);
			const { container, getByRole } = render(() => <StatusBar {...defaultProps} />);
			fireEvent.click(container.querySelector(".agentBadge")!);
			const panel = getByRole("region", { name: "Remaining quota and credits" });
			const [claude, codex] = panel.querySelectorAll(".quotaAccount");
			expect(claude.textContent).toContain("In use");
			expect(codex.textContent).toContain("79%");
			expect(codex.textContent).toMatch(/Credits\s*24\D00/);
			expect(codex.textContent).not.toContain("In use");
		});

		// Catches double-counted subscriptions, identity leaks and merges based on matching amounts.
		it("folds verified Codex aliases but keeps another account and both Claude profiles", async () => {
			const native = registryView("native", "codex-cli", "openai-codex", 21);
			const alias = registryView("alias", "ego", "openai", 21);
			const other = registryView("other", "ego", "openai", 21);
			alias.key.connection = "conn_alias_private";
			other.key.connection = "conn_other_private";
			native.snapshot!.account = alias.snapshot!.account = "same-account";
			other.snapshot!.account = "different-account";
			for (const row of [native, alias, other]) row.snapshot!.credits = "24";
			const claude = registryView("standard", "claude-code", "anthropic", 30);
			claude.state = "auth_invalid";
			claude.snapshot = null;
			const privateClaude = registryView("private", "claude-code", "anthropic", 54);
			privateClaude.key.credential = "/fixture/.claude-private";
			await open([native, alias, other, claude, privateClaude], ["ego", "alias"]);
			const { container, getByRole } = render(() => <StatusBar {...defaultProps} />);
			fireEvent.click(container.querySelector(".agentBadge")!);
			const panel = getByRole("region", { name: "Remaining quota and credits" });
			const rows = [...panel.querySelectorAll(".quotaAccount, .quotaStatus")].map((row) => row.textContent ?? "");
			expect(rows).toHaveLength(4);
			expect(rows.filter((text) => /Credits\s*24\D00/.test(text))).toHaveLength(2);
			expect(rows.find((text) => text.includes("In use"))).toContain("Codex");
			expect(panel.textContent).not.toContain("conn_");
			expect(panel.textContent).toContain("Sign-in needs attention");
			expect(rows.find((text) => text.includes(".claude-private"))).toContain("46%");
		});

		// Catches: the same provider reached through ego and its native CLI rendered as indistinguishable rows.
		it("names the agent that holds each account of the same provider", async () => {
			const native = registryView("native", "claude-code", "anthropic", 10);
			const viaEgo = registryView("via-ego", "ego", "anthropic", 20);
			viaEgo.key.connection = "conn_private";
			await open([native, viaEgo], ["claude", "native"]);
			const { container, getByRole } = render(() => <StatusBar {...defaultProps} />);
			fireEvent.click(container.querySelector(".agentBadge")!);
			const panel = getByRole("region", { name: "Remaining quota and credits" });
			const rows = [...panel.querySelectorAll(".quotaAccount")].map((row) => row.textContent ?? "");
			expect(rows.find((text) => text.includes("90%"))).toContain("via Claude Code");
			expect(rows.find((text) => text.includes("80%"))).toContain("via ego · Account 1");
		});

		// Catches: a correctly projected retry is dropped or placed in the rotating pool instead of the agent badge.
		it("renders_the_quota_retry_in_the_active_agent_badge_not_the_ticker_pool", async () => {
			const view = registryView("credits", "ego", "openai-codex", 21);
			view.snapshot!.credits = "8418.4673090000";
			await open([view], ["ego", "credits"]);
			const { container } = render(() => <StatusBar {...defaultProps} />);
			mockEmit("provider-quota-changed", { ...view, state: "backoff", retry_warning: true });
			expect(container.querySelector(".agentUsage")?.textContent?.trim()).toBe("7d: 21% · credits: 8418 left · retry");
			expect(container.querySelector(".tickerArea")?.textContent ?? "").not.toContain("retry");
		});

		// Catches: a Claude/Codex tab switch retaining the other provider's text or icon.
		it("switching_native_providers_keeps_icon_and_text_on_the_active_session", async () => {
			const ids = await open(
				[
					registryView("claude", "claude-code", "anthropic", 79),
					registryView("codex", "codex-cli", "openai-codex", 33),
				],
				["claude", "claude"],
				["codex", "codex"],
			);
			const { container } = render(() => <StatusBar {...defaultProps} />);
			const claudeIcon = container.querySelector(".agentBadge svg")?.innerHTML;
			expect(container.querySelector(".agentUsage")?.textContent?.trim()).toBe("7d: 79%");
			terminalsStore.setActive(ids[1]);
			expect(container.querySelector(".agentUsage")?.textContent?.trim()).toBe("7d: 33%");
			expect(container.querySelector(".agentBadge svg")?.innerHTML).not.toBe(claudeIcon);
			terminalsStore.setActive(ids[0]);
			expect(container.querySelector(".agentUsage")?.textContent?.trim()).toBe("7d: 79%");
			expect(container.querySelector(".agentBadge svg")?.innerHTML).toBe(claudeIcon);
		});

		// Catches: stale Codex binding text displayed beside the native Claude icon.
		it("mismatched_native_binding_renders_no_account_quota_in_badge", async () => {
			await open([registryView("claude", "ego", "openai-codex", 33)], ["claude", "claude"]);
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(container.querySelector(".agentUsage")).toBeNull();
			expect(container.querySelector(".tickerArea")?.textContent ?? "").not.toContain("33%");
		});

		// Catches: flicker on view refresh (a same-value republish repaints the badge).
		it("a same-value snapshot republish causes no DOM change", async () => {
			const view = registryView("s", "claude-code", "anthropic", 78);
			await open([view], ["claude", "s"]);
			const { container } = render(() => <StatusBar {...defaultProps} />);
			const badge = container.querySelector(".agentBadge")!;
			const mutations: MutationRecord[] = [];
			const observer = new MutationObserver((records) => mutations.push(...records));
			observer.observe(container, { subtree: true, childList: true, attributes: true, characterData: true });
			for (let i = 0; i < 5; i++) mockEmit("provider-quota-changed", structuredClone(view));
			await Promise.resolve();
			mutations.push(...observer.takeRecords());
			observer.disconnect();
			expect(mutations).toEqual([]);
			expect(container.querySelector(".agentBadge")).toBe(badge);
		});
	});

	it("opens the quota overview from the unchanged badge and navigates only from the dashboard button", () => {
		const openDashboard = vi.fn();
		mockTerminalGetActive.mockReturnValue({ agentType: "codex", sessionId: "codex-pty", usageLimit: null });
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Codex",
			sessionId: "codex-pty",
			text: "5h: 42% · week: 18%",
			priority: 42,
			ttlMs: 0,
			onClick: openDashboard,
		});

		const { container } = render(() => <StatusBar {...defaultProps} />);
		const badge = container.querySelector(".agentBadge");

		expect(badge?.textContent).toContain("5h: 42% · week: 18%");
		expect(container.querySelector(".tickerMessage")).toBeNull();
		fireEvent.click(badge!);
		expect(openDashboard).not.toHaveBeenCalled();
		fireEvent.click(container.querySelector("#quota-overview button")!);
		expect(openDashboard).toHaveBeenCalledOnce();
	});

	// Catches: plugin usage is absorbed into a badge beside cwd, outside the right-hand ticker group.
	it("groups plugin usage with tickers and controls, outside the cwd section", () => {
		mockTerminalGetActive.mockReturnValue({ agentType: "claude", sessionId: "claude-pty", usageLimit: null });
		statusBarTicker.addMessage({
			id: "usage",
			pluginId: "claude-usage",
			label: "Claude",
			sessionId: "claude-pty",
			text: "7d: 3% -6d",
			priority: 42,
			ttlMs: 0,
		});
		statusBarTicker.addMessage({ id: "agents", pluginId: "agents", text: "2 working", priority: 44, ttlMs: 0 });
		const { container } = render(() => <StatusBar {...defaultProps} cwd="/repo/path" />);
		const right = container.querySelector(".rightGroup");
		expect(right).not.toBeNull();
		expect(right?.querySelector(".agentBadge")?.textContent).toContain("7d: 3% -6d");
		expect(right?.querySelector(".tickerArea")).not.toBeNull();
		expect(right?.querySelector(".controls")).not.toBeNull();
		expect(container.querySelector(".section")?.querySelector(".agentBadge")).toBeNull();
		expect(right?.querySelector(".cwd")).toBeNull();
		expect(right?.children[0]).toBe(right?.querySelector(".agentBadge"));
		expect(right?.children[1]).toBe(right?.querySelector(".tickerArea"));
		expect(right?.children[2]).toBe(right?.querySelector(".section"));
	});

	it("renders the ticker area in the right-hand group, after the left section — catches the ticker rendered in the left group again", () => {
		statusBarTicker.addMessage({ id: "r", pluginId: "p", text: "right", priority: 44, ttlMs: 0 });
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const area = container.querySelector(".tickerArea")!;
		const left = container.querySelector(".section")!;
		expect(left.contains(area)).toBe(false);
		expect(area.parentElement?.classList.contains("rightGroup")).toBe(true);
		expect(left.compareDocumentPosition(area) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
	});

	describe("ticker layout", () => {
		let areaWidth = 0;
		let resizeCallback: (() => void) | null = null;
		const widthDescriptor = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");

		beforeEach(() => {
			// No layout engine: a probe is 10px per character, the area is whatever the test sets.
			Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
				configurable: true,
				get(this: HTMLElement) {
					if (this.classList.contains("tickerArea")) return areaWidth;
					if (this.parentElement?.classList.contains("tickerProbe")) return (this.textContent ?? "").length * 10;
					return 0;
				},
			});
			vi.stubGlobal(
				"ResizeObserver",
				class {
					constructor(cb: () => void) {
						resizeCallback = cb;
					}
					observe(): void {}
					unobserve(): void {}
					disconnect(): void {}
				},
			);
		});
		afterEach(() => {
			if (widthDescriptor) Object.defineProperty(HTMLElement.prototype, "offsetWidth", widthDescriptor);
			vi.unstubAllGlobals();
			resizeCallback = null;
		});

		const addThree = () => {
			for (const [id, priority] of [
				["a", 44],
				["b", 43],
				["c", 42],
			] as const) {
				statusBarTicker.addMessage({ id, pluginId: "p", text: id.repeat(10), priority, ttlMs: 0 });
			}
		};
		const shown = (container: HTMLElement) =>
			Array.from(container.querySelectorAll(".tickerArea > .tickerMessage"), (el) => el.textContent ?? "");

		it("shows every ticker side by side, without a badge, when the area has room — catches rotation while space is free", () => {
			areaWidth = 300;
			addThree();
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(shown(container)).toEqual(["a".repeat(10), "b".repeat(10), "c".repeat(10)]);
			expect(container.querySelector(".tickerBadge")).toBeNull();
		});

		it("pins what fits and rotates the rest in the last slot — catches a pinned ticker also rotating", () => {
			areaWidth = 299; // one pixel short of fitting all three
			addThree();
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(shown(container)[0]).toBe("a".repeat(10));
			expect(shown(container)).toHaveLength(2);
			expect(container.querySelector(".tickerBadge")?.textContent).toContain("1/");
			const seen = new Set<string>();
			for (let step = 0; step < 4; step++) {
				seen.add(shown(container)[1].replace(/\d+\/\d+ \u25B8/, ""));
				statusBarTicker._rotate();
			}
			expect([...seen].sort()).toEqual(["b".repeat(10), "c".repeat(10)]);
		});

		// Catches: content-sized flex layout uses the clipped rotating message as its
		// preferred width, so a wider parent never restores the complete pool.
		it("keeps the natural pool width through shrink and regrowth", () => {
			areaWidth = 300;
			addThree();
			const { container } = render(() => <StatusBar {...defaultProps} />);
			const area = container.querySelector<HTMLElement>(".tickerArea")!;
			expect(area.style.width).toBe("300px");
			areaWidth = 150;
			resizeCallback?.();
			expect(shown(container)).toHaveLength(1);
			expect(area.style.width).toBe("300px");
			areaWidth = 300;
			resizeCallback?.();
			expect(shown(container)).toHaveLength(3);
			expect(area.style.width).toBe("300px");
			expect(container.querySelector(".tickerBadge")).toBeNull();
		});

		it("re-lays out when the area widens, with no leftover badge", () => {
			areaWidth = 150;
			addThree();
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(container.querySelector(".tickerBadge")).not.toBeNull();
			areaWidth = 400;
			resizeCallback?.();
			expect(shown(container)).toHaveLength(3);
			expect(container.querySelector(".tickerBadge")).toBeNull();
		});
	});

	it("never rotates onto an empty slot on an agent tab — catches hidden usage message still occupying a rotation slot", () => {
		mockTerminalGetActive.mockReturnValue({ agentType: "codex", usageLimit: null });
		statusBarTicker.addMessage({ id: "stories", pluginId: "stories", text: "3 open stories", priority: 42, ttlMs: 0 });
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Codex",
			text: "5h: 42% · week: 18%",
			priority: 42,
			ttlMs: 0,
		});

		const { container } = render(() => <StatusBar {...defaultProps} />);
		for (let step = 0; step < 4; step++) {
			expect(container.querySelector(".tickerMessage")?.textContent).toContain("3 open stories");
			statusBarTicker._rotate();
		}
	});

	// Catches ego using a different icon, color, text, tooltip or severity for the same provider result.
	it("renders the same Codex badge for an ego session", () => {
		const ticker = {
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Codex",
			text: "7d: 58% -1d",
			tooltip: "7d: 58% -1d",
			priority: 58,
			ttlMs: 0,
		};
		mockTerminalGetActive.mockReturnValue({ agentType: "codex", sessionId: "codex-one", usageLimit: null });
		statusBarTicker.addMessage({ ...ticker, sessionId: "codex-one" });
		const native = render(() => <StatusBar {...defaultProps} />);
		const expected = native.container.querySelector(".agentBadge")?.outerHTML;
		native.unmount();
		statusBarTicker.clear();
		mockTerminalGetActive.mockReturnValue({ agentType: "ego", sessionId: "ego-one", usageLimit: null });
		statusBarTicker.addMessage({ ...ticker, sessionId: "ego-one" });
		const ego = render(() => <StatusBar {...defaultProps} />);
		expect(ego.container.querySelector(".agentBadge")?.outerHTML).toBe(expected);
	});

	it("hides absent and wrong-session ego data — catches stale usage leaking across ego tabs", () => {
		mockTerminalGetActive.mockReturnValue({ agentType: "ego", sessionId: "ego-two", usageLimit: null });
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Codex",
			sessionId: "ego-one",
			text: "7d: 58% -1d",
			priority: 0,
			ttlMs: 0,
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(container.querySelector(".agentUsage")).toBeNull();
		statusBarTicker.clear();
		expect(container.querySelector(".agentUsage")).toBeNull();
	});

	it("does not show stale Claude usage in an active Codex badge", () => {
		mockTerminalGetActive.mockReturnValue({ agentType: "codex", sessionId: "codex-pty", usageLimit: null });
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Claude",
			sessionId: "claude-pty",
			text: "5h: 99% · 7d: 88%",
			priority: 99,
			ttlMs: 0,
		});

		const { container } = render(() => <StatusBar {...defaultProps} />);
		const badge = container.querySelector(".agentBadge");

		expect(badge?.textContent).toContain("codex");
		expect(badge?.textContent).not.toContain("5h: 99%");
	});

	// The registry producer binds every usage message to its PTY session (agentUsage.ts).
	it.each([
		["claude", "Claude", "7d: 78%"],
		["codex", "Codex", "5h: 42% · 7d: 18%"],
	])(
		"shows a %s session's registry usage in its agent badge — catches the badge requiring a message without sessionId",
		(agentType, label, text) => {
			mockTerminalGetActive.mockReturnValue({ agentType, sessionId: `${agentType}-pty`, usageLimit: null });
			statusBarTicker.addMessage({
				id: "claude-usage:rate",
				pluginId: "claude-usage",
				label,
				sessionId: `${agentType}-pty`,
				text,
				priority: 10,
				ttlMs: 0,
			});
			statusBarTicker.addMessage({
				id: "stories",
				pluginId: "stories",
				text: "3 open stories",
				priority: 42,
				ttlMs: 0,
			});
			const { container } = render(() => <StatusBar {...defaultProps} />);
			expect(container.querySelector(".agentBadge .agentUsage")?.textContent?.trim()).toBe(text);
			expect(container.querySelector(".tickerArea")?.textContent).not.toContain(text);
		},
	);

	it("never shows the previous tab's usage after a Claude to Codex switch — catches stale cross-provider result during the switch", () => {
		const [active, setActive] = createSignal<Record<string, unknown>>({
			agentType: "claude",
			sessionId: "claude-pty",
			usageLimit: null,
		});
		mockTerminalGetActive.mockImplementation(() => active());
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Claude",
			sessionId: "claude-pty",
			text: "7d: 78%",
			priority: 50,
			ttlMs: 0,
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const usageText = () => container.querySelector(".agentBadge .agentUsage")?.textContent?.trim() ?? null;
		expect(usageText()).toBe("7d: 78%");
		setActive({ agentType: "codex", sessionId: "codex-pty", usageLimit: null });
		expect(usageText()).toBeNull();
		expect(container.textContent).not.toContain("7d: 78%");
		statusBarTicker.addMessage({
			id: "claude-usage:rate",
			pluginId: "claude-usage",
			label: "Codex",
			sessionId: "codex-pty",
			text: "5h: 12%",
			priority: 10,
			ttlMs: 0,
		});
		expect(usageText()).toBe("5h: 12%");
	});

	it("calls onToggleMarkdown when MD button clicked", () => {
		const onToggleMarkdown = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onToggleMarkdown={onToggleMarkdown} />);
		const mdBtn = findToggleByTitle(container, "Markdown")!;
		fireEvent.click(mdBtn);
		expect(onToggleMarkdown).toHaveBeenCalledOnce();
	});

	it("calls onToggleDiff when Git button clicked", () => {
		const onToggleDiff = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onToggleDiff={onToggleDiff} />);
		const gitBtn = findToggleByTitle(container, "Git")!;
		fireEvent.click(gitBtn);
		expect(onToggleDiff).toHaveBeenCalledOnce();
	});

	// A plain directory registered as a repo has no git index. Querying it made
	// `get_working_tree_status` fail on every repo-revision bump, flooding the log.
	it("does not query the working tree for a plain (non-git) directory", () => {
		mockIsGitRepo.mockReturnValue(false);
		render(() => <StatusBar {...defaultProps} currentRepoPath="/plain-dir" />);
		const calls = mockInvoke.mock.calls.filter((c) => c[0] === "get_working_tree_status");
		expect(calls).toHaveLength(0);
	});

	it("queries the working tree for a git repo", () => {
		render(() => <StatusBar {...defaultProps} currentRepoPath="/git-repo" />);
		const calls = mockInvoke.mock.calls.filter((c) => c[0] === "get_working_tree_status");
		expect(calls).toHaveLength(1);
	});

	it("does not render githubStatus when github status is null", () => {
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const githubStatus = container.querySelector(".githubStatus");
		expect(githubStatus).toBeNull();
	});

	it("shows PrBadge when githubStore has PR data for active branch", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData());
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const githubStatus = container.querySelector(".githubStatus");
		expect(githubStatus).not.toBeNull();
		const badges = githubStatus!.querySelectorAll("[data-testid='status-badge']");
		const prBadge = Array.from(badges).find((b) => b.textContent?.includes("PR #42"));
		expect(prBadge).toBeDefined();
	});

	it("shows CiBadge when githubStore has checks with total > 0", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(
			makePrData({
				checks: { passed: 3, failed: 0, pending: 0, total: 3 },
			}),
		);
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const githubStatus = container.querySelector(".githubStatus");
		expect(githubStatus).not.toBeNull();
		const badges = githubStatus!.querySelectorAll("[data-testid='status-badge']");
		const ciBadge = Array.from(badges).find((b) => b.textContent?.includes("CI passed"));
		expect(ciBadge).toBeDefined();
	});

	// Catches: the CI badge opening nothing, or the PR tab on a branch other than the focused one.
	it("CI badge click opens the PR tab on the focused branch", async () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(
			makePrData({
				checks: { passed: 3, failed: 0, pending: 0, total: 3 },
			}),
		);
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);

		const ciBadge = findCiBadgeWrapper(container);
		fireEvent.click(ciBadge);

		expect(prTabStore.target()).toEqual({ repoPath: "/repo", branch: "main" });
		expect(uiStore.state.gitPanelRequestedTab).toBe("pr");
		prTabStore.unpin();
	});

	it("does not render CI badge when no currentRepoPath", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		// Even if githubStore has PR data, without currentRepoPath the activePrData memo returns null
		mockGetBranchPrData.mockReturnValue(
			makePrData({
				checks: { passed: 1, failed: 0, pending: 0, total: 1 },
			}),
		);
		const { container } = render(() => <StatusBar {...defaultProps} />);

		const badges = container.querySelectorAll(".githubStatus [data-testid='status-badge']");
		const ciBadge = Array.from(badges).find((b) => b.textContent?.includes("CI"));
		expect(ciBadge).toBeUndefined();
	});

	it("shows CiBadge with failure state", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(
			makePrData({
				checks: { passed: 2, failed: 1, pending: 0, total: 3 },
			}),
		);
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const badges = container.querySelectorAll("[data-testid='status-badge']");
		const ciBadge = Array.from(badges).find((b) => b.textContent?.includes("CI failed"));
		expect(ciBadge).toBeDefined();
	});

	// Catches: the PR pill still opening a removed popover instead of the PR tab.
	it("opens the PR tab when PrBadge is clicked", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData());
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const badges = container.querySelectorAll("[data-testid='status-badge']");
		const prBadge = Array.from(badges).find((b) => b.textContent?.includes("PR #42"))!;
		fireEvent.click(prBadge);
		expect(prTabStore.target()).toEqual({ repoPath: "/repo", branch: "main" });
		expect(uiStore.state.gitPanelRequestedTab).toBe("pr");
		prTabStore.unpin();
	});

	it("shows mic button when dictation is enabled", () => {
		mockDictationState.enabled = true;
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation");
		expect(micBtn).not.toBeNull();
	});

	it("does not show mic button when dictation is disabled", () => {
		mockDictationState.enabled = false;
		const { container } = render(() => <StatusBar {...defaultProps} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation");
		expect(micBtn).toBeNull();
	});

	it("calls onDictationStart on mouseDown", () => {
		mockDictationState.enabled = true;
		const onDictationStart = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onDictationStart={onDictationStart} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation")!;
		fireEvent.mouseDown(micBtn, { button: 0 });
		expect(onDictationStart).toHaveBeenCalled();
	});

	it("calls onDictationStop on mouseUp when recording", () => {
		mockDictationState.enabled = true;
		mockDictationState.recording = true;
		const onDictationStop = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onDictationStop={onDictationStop} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation")!;
		fireEvent.mouseUp(micBtn, { button: 0 });
		expect(onDictationStop).toHaveBeenCalled();
	});

	it("calls onDictationStop on mouseUp even when recording is false (start in-flight)", () => {
		mockDictationState.enabled = true;
		mockDictationState.recording = false; // start hasn't resolved yet
		const onDictationStop = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onDictationStop={onDictationStop} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation")!;
		fireEvent.mouseUp(micBtn, { button: 0 });
		expect(onDictationStop).toHaveBeenCalled();
	});

	it("calls onDictationStop on mouseLeave when recording", () => {
		mockDictationState.enabled = true;
		mockDictationState.recording = true;
		const onDictationStop = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onDictationStop={onDictationStop} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation")!;
		fireEvent.mouseLeave(micBtn);
		expect(onDictationStop).toHaveBeenCalled();
	});

	it("calls onDictationStop on mouseLeave when loading (start in-flight)", () => {
		mockDictationState.enabled = true;
		mockDictationState.recording = false;
		mockDictationState.loading = true;
		const onDictationStop = vi.fn();
		const { container } = render(() => <StatusBar {...defaultProps} onDictationStop={onDictationStop} />);
		const micBtn = findToggleByTitle(container, "Voice Dictation")!;
		fireEvent.mouseLeave(micBtn);
		expect(onDictationStop).toHaveBeenCalled();
	});

	it("offers no hands-free control: it starts from the Command Palette", () => {
		mockDictationState.enabled = true;
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(findToggleByTitle(container, "hands-free")).toBeNull();
	});

	it("does not show PrBadge for CLOSED PR", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData({ state: "CLOSED" }));
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		// CLOSED PR hides the entire github section (no activePrData)
		const githubStatus = container.querySelector(".githubStatus");
		expect(githubStatus).toBeNull();
	});

	it("shows PrBadge for MERGED PR with recent user activity", () => {
		vi.setSystemTime(10000);
		mockLastActivityAt.mockReturnValue(9000); // active 1s ago
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData({ state: "MERGED" }));
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const githubStatus = container.querySelector(".githubStatus");
		const badges = githubStatus!.querySelectorAll("[data-testid='status-badge']");
		const prBadge = Array.from(badges).find((b) => b.textContent?.includes("PR #42"));
		expect(prBadge).toBeDefined();
	});

	it("hides PrBadge for MERGED PR after 5 min of accumulated activity", () => {
		vi.setSystemTime(400_000); // 400s in
		// Simulate: last activity was long ago, and accumulated activity exceeds 5 min
		// This tests the mergedActivityMs accumulation logic
		mockLastActivityAt.mockReturnValue(0); // no recent activity
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData({ state: "MERGED" }));
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);

		// Simulate 301 seconds of activity ticking (each tick adds 1s when user is active)
		for (let i = 0; i < 301; i++) {
			vi.setSystemTime(400_000 + (i + 1) * 1000);
			mockLastActivityAt.mockReturnValue(400_000 + (i + 1) * 1000 - 500); // active within 2s
			vi.advanceTimersByTime(1000);
		}

		// After 5+ min of accumulated activity, the entire github section is hidden
		const githubStatus = container.querySelector(".githubStatus");
		expect(githubStatus).toBeNull();
	});

	it("OPEN PR still renders normally", () => {
		mockGitHubStatus.mockReturnValue({
			current_branch: "main",
			ahead: 0,
			behind: 0,
		});
		mockGetBranchPrData.mockReturnValue(makePrData({ state: "OPEN" }));
		const { container } = render(() => <StatusBar {...defaultProps} currentRepoPath="/repo" />);
		const githubStatus = container.querySelector(".githubStatus");
		const badges = githubStatus!.querySelectorAll("[data-testid='status-badge']");
		const prBadge = Array.from(badges).find((b) => b.textContent?.includes("PR #42"));
		expect(prBadge).toBeDefined();
	});

	// The offline notice exists so a disconnected machine is named once, instead
	// of surfacing as every operation on its repos failing separately. A machine
	// holding no registered repo is silent: not being connected to it is the
	// normal resting state.
	it("names a disconnected machine that holds a registered repo", () => {
		mockGetAllReposOrdered.mockReturnValue([{ path: "/r", connectionId: "c1" }]);
		mockGetConnections.mockReturnValue({
			c1: { connection: { id: "c1", name: "lab-linux" }, status: "disconnected" },
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(container.textContent).toContain("lab-linux");
	});

	it("stays silent for a disconnected machine with no registered repo", () => {
		mockGetAllReposOrdered.mockReturnValue([]);
		mockGetConnections.mockReturnValue({
			c1: { connection: { id: "c1", name: "lab-linux" }, status: "disconnected" },
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(container.textContent).not.toContain("lab-linux");
	});

	it("stays silent for a connected machine that holds a registered repo", () => {
		mockGetAllReposOrdered.mockReturnValue([{ path: "/r", connectionId: "c1" }]);
		mockGetConnections.mockReturnValue({
			c1: { connection: { id: "c1", name: "lab-linux" }, status: "connected" },
		});
		const { container } = render(() => <StatusBar {...defaultProps} />);
		expect(container.textContent).not.toContain("lab-linux");
	});

	// Catches: the recovery status renders in the left group (mid-bar after the repository path)
	// instead of beside the right-aligned ticker area.
	it("renders the provider recovery status inside the right group, outside the cwd section", () => {
		mockTerminalGetActive.mockReturnValue({
			sessionId: "s1",
			agentType: "claude",
			providerRecovery: { phase: "waiting", attempt: 1, next_attempt_ms: null },
		});
		const { container } = render(() => <StatusBar {...defaultProps} cwd="/repo/path" />);
		const status = Array.from(container.querySelectorAll('[role="status"]')).find((e) =>
			e.textContent?.includes("Force retry"),
		);
		expect(status).toBeTruthy();
		const right = status!.parentElement!;
		expect(right.classList.contains("rightGroup")).toBe(true);
		const bar = right.parentElement!;
		expect(bar.firstElementChild!.contains(status!)).toBe(false);
		expect(bar.firstElementChild!.textContent).toContain("/repo/path");
	});
});
