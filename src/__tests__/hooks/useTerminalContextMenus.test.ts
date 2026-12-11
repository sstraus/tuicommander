import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { mockAgentConfigs, mockRemoteAgentConfigs, mockContextActions, mockTerminals, mockWriteClipboard, mockRpc } =
	vi.hoisted(() => ({
		mockAgentConfigs: { getRunConfigs: vi.fn() },
		mockRemoteAgentConfigs: { getRunConfigs: vi.fn() },
		mockContextActions: { getActions: vi.fn(), getContextActions: vi.fn() },
		mockTerminals: {
			state: { activeId: null as string | null },
			getActive: vi.fn(),
			get: vi.fn(),
			update: vi.fn(),
		},
		mockWriteClipboard: vi.fn(),
		mockRpc: vi.fn(),
	}));

vi.mock("../../invoke", () => ({ invoke: vi.fn().mockResolvedValue(undefined) }));
vi.mock("../../platform", () => ({ getModifierSymbol: () => "⌘", isWindows: vi.fn(() => false) }));
// Two machines: `REMOTE_REPO` is held by another box and answers with its own
// run configs. Which connection a path maps to is resolved by the registry and
// asserted in remoteRepoRouting.test.ts against the URL that leaves the process;
// what matters here is that the menu asks per repository at all.
vi.mock("../../stores/agentConfigs", () => {
	const REMOTE = "/srv/work/api";
	const configsFor = (repoPath?: string | null) => (repoPath === REMOTE ? mockRemoteAgentConfigs : mockAgentConfigs);
	return {
		agentConfigsStore: mockAgentConfigs,
		agentConfigsForRepo: (repoPath?: string | null) => configsFor(repoPath),
		ensureAgentConfigsForRepo: (repoPath?: string | null) => Promise.resolve(configsFor(repoPath)),
	};
});
const REMOTE_REPO = "/srv/work/api";
vi.mock("../../stores/contextMenuActionsStore", () => ({ contextMenuActionsStore: mockContextActions }));
vi.mock("../../stores/repositories", () => ({ repositoriesStore: { state: { activeRepoPath: "/repo" } } }));
vi.mock("../../stores/settings", () => ({
	settingsStore: { state: { shell: null as string | null }, isAgentEnabled: vi.fn(() => true) },
}));
vi.mock("../../stores/terminals", () => ({ terminalsStore: mockTerminals }));
vi.mock("../../utils/clipboard", () => ({ writeClipboard: mockWriteClipboard }));
vi.mock("../../utils/hotkey", () => ({ keyFor: (action: string) => action }));
vi.mock("../../utils/sendCommand", () => ({
	getShellFamily: vi.fn().mockResolvedValue("posix"),
	sendCommand: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../transport", () => ({ rpc: mockRpc }));

import { useAgentDetection } from "../../hooks/useAgentDetection";
import { useTerminalContextMenus as createTerminalContextMenus } from "../../hooks/useTerminalContextMenus";
import { invoke } from "../../invoke";
import { isWindows } from "../../platform";
import { appLogger } from "../../stores/appLogger";
import { paneLayoutStore } from "../../stores/paneLayout";
import { settingsStore } from "../../stores/settings";
import { getShellFamily, sendCommand } from "../../utils/sendCommand";

const menuDisposers: Array<() => void> = [];
function useTerminalContextMenus(options: Parameters<typeof createTerminalContextMenus>[0]) {
	return createRoot((dispose) => {
		menuDisposers.push(dispose);
		return createTerminalContextMenus(options);
	});
}
afterEach(() => {
	for (const dispose of menuDisposers.splice(0)) dispose();
});

function createOptions(available: Array<{ type: string }> = []) {
	const detected = available.map((agent) => ({ ...agent, available: true }));
	return {
		contextMenuVisible: () => false,
		agentDetection: {
			getAvailable: vi.fn(() => detected),
			detections: vi.fn(() => new Map(detected.map((agent) => [agent.type, agent]))),
		},
		gitOps: { handleAddTerminalToWorkspace: vi.fn().mockResolvedValue("new-term") },
		splitPanes: { handleSplit: vi.fn() },
		terminalLifecycle: { copyFromTerminal: vi.fn(), pasteToTerminal: vi.fn(), clearTerminal: vi.fn() },
		closeActiveTabOrPane: vi.fn(),
		openPromptInspector: vi.fn(),
		setTermRenameDefault: vi.fn(),
		setTermRenamePromptVisible: vi.fn(),
	};
}

describe("useTerminalContextMenus", () => {
	beforeEach(async () => {
		await (await import("../../stores/activityStore")).activityStore.hydrate();
		localStorage.clear();
		mockTerminals.state.activeId = null;
		mockTerminals.get.mockReset();
		mockTerminals.getActive.mockReset();
		mockTerminals.update.mockClear();
		mockAgentConfigs.getRunConfigs.mockReset().mockReturnValue([]);
		mockRemoteAgentConfigs.getRunConfigs.mockReset().mockReturnValue([]);
		mockContextActions.getActions.mockReset().mockReturnValue([]);
		mockContextActions.getContextActions.mockReset().mockReturnValue([]);
		mockWriteClipboard.mockReset().mockResolvedValue(undefined);
		mockRpc.mockReset().mockImplementation(async (_command: string, args: { args?: string[] }) => args?.args ?? []);
		vi.mocked(getShellFamily).mockResolvedValue("posix");
		vi.mocked(isWindows).mockReturnValue(false);
		settingsStore.state.shell = null;
	});

	it("builds core terminal actions and disables splitting without an active terminal", () => {
		const options = createOptions();
		const menus = useTerminalContextMenus(options as never);

		const items = menus.getContextMenuItems();

		expect(items.map((item) => item.label)).toEqual(
			expect.arrayContaining(["Copy", "Paste", "Split Right", "Clear", "Close Terminal"]),
		);
		// Catches the least relevant inspector appearing before everyday terminal actions.
		expect(items[0]?.label).not.toBe("Inspect Launch Instructions…");
		expect(items.find((item) => item.label === "Split Right")?.disabled).toBe(true);
	});

	it("hides diagnostics without a captured launch receipt and shows it when capture exists", async () => {
		mockTerminals.getActive.mockReturnValue({ sessionId: "one" });
		vi.mocked(invoke).mockResolvedValueOnce({ sections: [{ status: "not_observable" }] });
		const options = createOptions();
		const [visible, setVisible] = createSignal(false);
		options.contextMenuVisible = visible;
		let dispose!: () => void;
		const menu = createRoot((d) => {
			dispose = d;
			return useTerminalContextMenus(options as never);
		});
		setVisible(true);
		await new Promise((resolve) => setTimeout(resolve, 0));
		expect(menu.getContextMenuItems().find((item) => item.label === "Diagnostics")).toBeUndefined();
		setVisible(false);
		vi.mocked(invoke).mockResolvedValueOnce({ sections: [{ status: "served" }] });
		setVisible(true);
		await new Promise((resolve) => setTimeout(resolve, 0));
		const items = menu.getContextMenuItems();
		expect(items.at(-2)?.children?.[0]?.label).toBe("Inspect Launch Instructions…");
		dispose();
	});

	it("ignores a receipt that arrives after the active session changes", async () => {
		let resolveReceipt!: (value: unknown) => void;
		vi.mocked(invoke).mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveReceipt = resolve;
				}),
		);
		mockTerminals.getActive.mockReturnValue({ sessionId: "one" });
		const options = createOptions();
		const [visible, setVisible] = createSignal(false);
		options.contextMenuVisible = visible;
		const menu = useTerminalContextMenus(options as never);
		setVisible(true);
		mockTerminals.getActive.mockReturnValue({ sessionId: "two" });
		resolveReceipt({ sections: [{ status: "served" }] });
		await new Promise((resolve) => setTimeout(resolve, 0));
		expect(menu.getContextMenuItems().find((item) => item.label === "Diagnostics")).toBeUndefined();
	});

	describe("Remove from Split", () => {
		afterEach(() => {
			paneLayoutStore.reset();
			paneLayoutStore._testCancelPendingSave();
		});

		it("removes the terminal that opened the menu even if focus changes before selection", () => {
			const first = paneLayoutStore.createGroup();
			paneLayoutStore.setRoot({ type: "leaf", id: first });
			paneLayoutStore.addTab(first, { id: "term-1", type: "terminal" });
			const second = paneLayoutStore.split(first, "vertical")!;
			paneLayoutStore.addTab(second, { id: "term-2", type: "terminal" });
			paneLayoutStore.addTab(second, { id: "term-3", type: "terminal" });
			const menus = useTerminalContextMenus(createOptions() as never);
			const removalItem = () => menus.getContextMenuItems().find(({ label }) => label === "Remove from Split");
			mockTerminals.state.activeId = "term-2";
			const item = removalItem();
			expect(item).toBeDefined();

			mockTerminals.state.activeId = "term-1";
			item!.action();
			expect(paneLayoutStore.getGroupForTab("term-2")).toBeNull();
			expect(paneLayoutStore.getGroupForTab("term-1")).toBe(first);
			expect(paneLayoutStore.getGroupForTab("term-3")).toBe(second);

			mockTerminals.state.activeId = "term-2";
			expect(removalItem()).toBeUndefined();
		});
	});

	it("copies only the last command block output", async () => {
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({
			historyBase: 0,
			commandBlocks: [{ executionLine: 10, endLine: 13 }],
			ref: { getBufferLines: vi.fn().mockResolvedValue(["output", ""]) },
		});
		const items = useTerminalContextMenus(createOptions() as never).getContextMenuItems();

		await items.find((item) => item.label === "Copy Block Output")?.action();

		expect(mockWriteClipboard).toHaveBeenCalledWith("output");
	});

	it("logs instead of leaving an unhandled rejection when Copy Block Output's clipboard write is denied", async () => {
		const unhandled = vi.fn();
		process.on("unhandledRejection", unhandled);
		try {
			mockTerminals.state.activeId = "term-1";
			mockTerminals.get.mockReturnValue({
				historyBase: 0,
				commandBlocks: [{ executionLine: 1, endLine: 3 }],
				ref: { getBufferLines: vi.fn().mockResolvedValue(["output", ""]) },
			});
			const err = new DOMException("Write permission denied.", "NotAllowedError");
			mockWriteClipboard.mockRejectedValueOnce(err);
			const warn = vi.spyOn(appLogger, "warn").mockImplementation(() => {});
			const items = useTerminalContextMenus(createOptions() as never).getContextMenuItems();

			await items.find((item) => item.label === "Copy Block Output")?.action();
			await new Promise((r) => setTimeout(r, 20));

			expect(warn).toHaveBeenCalledWith("terminal", "Copy Block Output failed", { error: String(err) });
			expect(unhandled).not.toHaveBeenCalled();
		} finally {
			process.off("unhandledRejection", unhandled);
		}
	});

	// Catches: all-time block coordinates are passed to the retained-grid API after eviction.
	it("copies the retained part of a block and ignores fully evicted output", async () => {
		mockTerminals.state.activeId = "term-1";
		const getBufferLines = vi.fn().mockResolvedValue(["retained"]);
		const term = { historyBase: 12, commandBlocks: [{ executionLine: 10, endLine: 15 }], ref: { getBufferLines } };
		mockTerminals.get.mockReturnValue(term);
		const items = useTerminalContextMenus(createOptions() as never).getContextMenuItems();
		await items.find((item) => item.label === "Copy Block Output")?.action();
		expect(getBufferLines).toHaveBeenCalledWith(0, 3);
		getBufferLines.mockClear();
		term.historyBase = 15;
		await items.find((item) => item.label === "Copy Block Output")?.action();
		expect(getBufferLines).not.toHaveBeenCalled();
	});

	// Catches: flat labels leak default suffixes, hide multiple config names, or lose the selected command.
	it.each([0, 1, 2])("keeps structured agent/config presentation for %i run configs", async (count) => {
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		const configs = [
			{ name: "Fast", command: "claude", args: ["--model", "sonnet"], is_default: false },
			{ name: "Thorough", command: "claude", args: ["--model", "opus"], is_default: true },
		].slice(0, count);
		mockAgentConfigs.getRunConfigs.mockReturnValue(configs);
		const items = await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never).buildNewTabAgentMenuItems(
			"/repo",
			"feature",
		);
		expect(
			items.map(({ label, agentType, agentName, configName, isDefault }) => ({
				label,
				agentType,
				agentName,
				configName,
				isDefault,
			})),
		).toEqual(
			count === 2
				? [
						{
							label: "Claude Code Fast",
							agentType: "claude",
							agentName: "Claude Code",
							configName: "Fast",
							isDefault: false,
						},
						{
							label: "Claude Code Thorough",
							agentType: "claude",
							agentName: "Claude Code",
							configName: "Thorough",
							isDefault: true,
						},
					]
				: [
						{
							label: "Claude Code",
							agentType: "claude",
							agentName: "Claude Code",
							configName: undefined,
							isDefault: count === 0,
						},
					],
		);
		await items.at(-1)!.action();
		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({
				agentLaunchCommand: count === 2 ? "claude --model opus" : count === 1 ? "claude --model sonnet" : "claude",
				launchTitlePending: true,
			}),
		);
	});

	it("creates and configures a branch terminal from the sidebar agent action", async () => {
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		const options = createOptions([{ type: "claude" }]);
		const menus = useTerminalContextMenus(options as never);

		const item = menus.buildSidebarAgentMenuItems("/repo", "feature")[0];
		await item.action();

		expect(options.gitOps.handleAddTerminalToWorkspace).toHaveBeenCalledWith("/repo", "feature");
		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({
				name: "Claude Code",
				nameIsCustom: false,
				agentType: "claude",
				agentLaunchCommand: "claude",
			}),
		);
	});

	it("runs the selected agent in the active shell and records its resume command", async () => {
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({
			id: "term-1",
			ref: {},
			sessionId: "session-1",
			tuicSession: "tuic-1",
			cwd: "/repo",
		});
		const menus = useTerminalContextMenus(createOptions([{ type: "claude" }]) as never);
		const agentMenu = menus.getContextMenuItems().find((item) => item.label === "Agents");
		await agentMenu?.children?.[0]?.action();
		expect(sendCommand).toHaveBeenCalledWith(expect.any(Function), "claude", null, "posix");
		expect(mockTerminals.update).toHaveBeenCalledWith(
			"term-1",
			expect.objectContaining({
				agentLaunchCommand: "claude",
				name: "Claude Code",
				nameIsCustom: false,
			}),
		);
	});

	it.each(["codex", "grok"])("passes native scrollback to %s from the active agent menu", async (agentType) => {
		mockRpc.mockResolvedValueOnce(["--no-alt-screen"]);
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({
			id: "term-1",
			ref: {},
			sessionId: "session-1",
			tuicSession: "tuic-1",
			cwd: "/repo",
		});
		const menus = useTerminalContextMenus(createOptions([{ type: agentType }]) as never);
		const agentMenu = menus.getContextMenuItems().find((item) => item.label === "Agents");
		await agentMenu?.children?.[0]?.action();
		expect(sendCommand).toHaveBeenCalledWith(expect.any(Function), `${agentType} --no-alt-screen`, null, "posix");
	});

	/**
	 * The tab runs on the machine that holds the repo, so the command typed into
	 * it has to come from that machine's `agents.json`. The local wrapper would
	 * name a path the remote box does not have.
	 */
	it("launches a remote repo's tab with that machine's run config", async () => {
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "mac", command: "c2", args: ["--model", "opus"], is_default: true },
		]);
		mockRemoteAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "vps", command: "/opt/claude/bin/claude", args: ["--model", "opus"], is_default: true },
		]);
		const options = createOptions([{ type: "claude" }]);
		const menus = useTerminalContextMenus(options as never);

		await menus.buildSidebarAgentMenuItems(REMOTE_REPO, "feature")[0].action();

		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({ agentLaunchCommand: "/opt/claude/bin/claude --model opus" }),
		);
	});

	it("keeps a local repo's tab on the local run config", async () => {
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([{ name: "mac", command: "c2", args: [], is_default: true }]);
		mockRemoteAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "vps", command: "/opt/claude/bin/claude", args: [], is_default: true },
		]);
		const options = createOptions([{ type: "claude" }]);
		const menus = useTerminalContextMenus(options as never);

		await menus.buildSidebarAgentMenuItems("/repo", "feature")[0].action();

		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({ agentLaunchCommand: "c2" }),
		);
	});

	// Catches: the active menu drops env or splits a quoted value into shell tokens.
	it("scopes a quoted run-config value to the active POSIX agent command", async () => {
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{
				name: "private",
				command: "claude",
				args: [],
				env: { CLAUDE_CONFIG_DIR: "/my 'private' config" },
				is_default: true,
			},
		]);

		const menu = useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.getContextMenuItems()
			.find((item) => item.label === "Agents");
		await menu?.children?.[0]?.action();

		expect(sendCommand).toHaveBeenCalledWith(
			expect.any(Function),
			"env CLAUDE_CONFIG_DIR='/my '\\''private'\\'' config' claude",
			null,
			"posix",
		);
		expect(mockTerminals.update).toHaveBeenCalledWith(
			"term-1",
			expect.objectContaining({ agentLaunchCommand: "claude" }),
		);
	});

	// Catches: sidebar launch reads this desktop's config or exports into the new shell.
	it("uses the selected remote run-config environment only for the sidebar agent", async () => {
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		mockRemoteAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "remote", command: "claude", args: [], env: { PROFILE: "a b" }, is_default: true },
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.buildSidebarAgentMenuItems(REMOTE_REPO, "feature")[0]
			.action();

		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({ pendingInitCommand: "env PROFILE='a b' claude", agentLaunchCommand: "claude" }),
		);
	});

	// Catches: a menu config spoofs TUIC identity or treats an empty value as absent.
	it.each(["active", "sidebar"])(
		"protects peer identity while retaining an empty value in %s launch overrides",
		async (path) => {
			const config = {
				name: "private",
				command: "claude",
				args: [],
				env: { TUIC_SESSION: "spoof", TUIC_PARENT: "spoof", EMPTY: "" },
				is_default: true,
			};
			mockAgentConfigs.getRunConfigs.mockReturnValue([config]);
			mockTerminals.state.activeId = "term-1";
			mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1", agentType: null, commandBlocks: [] });
			mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
			const menus = useTerminalContextMenus(createOptions([{ type: "claude" }]) as never);
			if (path === "active") {
				await menus
					.getContextMenuItems()
					.find((item) => item.label === "Agents")
					?.children?.[0]?.action();
				expect(sendCommand).toHaveBeenCalledWith(expect.any(Function), "env EMPTY='' claude", null, "posix");
			} else {
				await menus.buildSidebarAgentMenuItems("/repo", "feature")[0].action();
				expect(mockTerminals.update).toHaveBeenCalledWith(
					"new-term",
					expect.objectContaining({ pendingInitCommand: "env EMPTY='' claude" }),
				);
			}
		},
	);

	// Catches: submenu actions reuse the first run config's environment.
	it("uses the selected active submenu's env instead of another run config's env", async () => {
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "first", command: "claude", args: [], env: { PROFILE: "first" }, is_default: true },
			{ name: "second", command: "claude", args: [], env: { PROFILE: "second" }, is_default: false },
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.getContextMenuItems()
			.find((item) => item.label === "Agents")
			?.children?.[0]?.children?.[1]?.action();

		expect(sendCommand).toHaveBeenCalledWith(expect.any(Function), "env PROFILE='second' claude", null, "posix");
	});

	// Catches: cmd or PowerShell parses an unquoted value before the agent starts.
	it("launches the active Windows agent with scoped environment without exposing a quoted value in the shell line", async () => {
		vi.mocked(isWindows).mockReturnValue(true);
		vi.mocked(getShellFamily).mockResolvedValue("windows-native");
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{
				name: "private",
				command: "claude",
				args: [],
				env: { PROFILE: "a 'quote' & space", TUIC_PARENT: "spoof" },
				is_default: true,
			},
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.getContextMenuItems()
			.find((item) => item.label === "Agents")
			?.children?.[0]?.action();

		const line = vi.mocked(sendCommand).mock.calls.at(-1)?.[1] ?? "";
		expect(line).toMatch(/^powershell\.exe -NoProfile -EncodedCommand [A-Za-z0-9+/=]+$/);
		expect(line).not.toContain("a 'quote' & space");
		const script = Buffer.from(line.split(" ").at(-1) ?? "", "base64").toString("utf16le");
		expect(script).toContain("PROFILE");
		expect(script).toContain("a ''quote'' & space");
		expect(script).toContain("claude");
		expect(script).not.toContain("TUIC_PARENT");
	});

	// Catches: Windows accepts a differently cased run-config key as a TUIC identity override.
	it.each(["tuic_session", "TuIc_SeSsIoN", "tuic_parent"])(
		"omits protected Windows identity override %s while retaining an ordinary variable",
		async (protectedKey) => {
			vi.mocked(isWindows).mockReturnValue(true);
			vi.mocked(getShellFamily).mockResolvedValue("windows-native");
			mockTerminals.state.activeId = "term-1";
			mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
			mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
			mockAgentConfigs.getRunConfigs.mockReturnValue([
				{
					name: "private",
					command: "claude",
					args: [],
					env: { [protectedKey]: "spoof", PROFILE: "safe" },
					is_default: true,
				},
			]);

			await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
				.getContextMenuItems()
				.find((item) => item.label === "Agents")
				?.children?.[0]?.action();

			const line = vi.mocked(sendCommand).mock.calls.at(-1)?.[1] ?? "";
			const script = Buffer.from(line.split(" ").at(-1) ?? "", "base64").toString("utf16le");
			expect(script).toBe("$env:PROFILE = 'safe'; Invoke-Expression 'claude'");
		},
	);

	// Catches: code-point iteration drops the low surrogate from non-BMP text.
	it.each([
		{
			value: "prefix😀suffix",
			command: "claude",
			expected: "$env:PROFILE = 'prefix😀suffix'; Invoke-Expression 'claude'",
		},
		{ value: "😀", command: "claude", expected: "$env:PROFILE = '😀'; Invoke-Expression 'claude'" },
		{ value: "plain", command: "claude 😀", expected: "$env:PROFILE = 'plain'; Invoke-Expression 'claude 😀'" },
	])("preserves UTF-16LE astral text in Windows menu launch: $expected", async ({ value, command, expected }) => {
		vi.mocked(isWindows).mockReturnValue(true);
		vi.mocked(getShellFamily).mockResolvedValue("windows-native");
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ agentType: null, commandBlocks: [] });
		mockTerminals.getActive.mockReturnValue({ id: "term-1", ref: {}, sessionId: "session-1", cwd: "/repo" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "private", command, args: [], env: { PROFILE: value }, is_default: true },
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.getContextMenuItems()
			.find((item) => item.label === "Agents")
			?.children?.[0]?.action();

		const line = vi.mocked(sendCommand).mock.calls.at(-1)?.[1] ?? "";
		const script = Buffer.from(line.split(" ").at(-1) ?? "", "base64").toString("utf16le");
		expect(script).toBe(expected);
	});

	// Catches: the sidebar assumes POSIX syntax on native Windows shells.
	it.each(["cmd.exe", "powershell.exe"])("launches a sidebar agent with scoped env in %s", async (shell) => {
		vi.mocked(isWindows).mockReturnValue(true);
		settingsStore.state.shell = shell;
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{
				name: "private",
				command: "claude",
				args: ["--model", "opus"],
				env: { PROFILE: "a b", ICON: "😀", tuic_parent: "spoof" },
				is_default: true,
			},
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.buildSidebarAgentMenuItems("/repo", "feature")[0]
			.action();

		const update = mockTerminals.update.mock.calls.at(-1)?.[1];
		const line = update?.pendingInitCommand ?? "";
		expect(line).toMatch(/^powershell\.exe -NoProfile -EncodedCommand [A-Za-z0-9+/=]+$/);
		expect(line).not.toContain("a b");
		const script = Buffer.from(line.split(" ").at(-1) ?? "", "base64").toString("utf16le");
		expect(script).toBe("$env:PROFILE = 'a b'; $env:ICON = '😀'; Invoke-Expression 'claude --model opus'");
		expect(update?.agentLaunchCommand).toBe("claude --model opus");
	});

	// Catches: host Windows detection selects PowerShell syntax for Git Bash.
	it("uses POSIX quoting for a Windows Git Bash sidebar terminal", async () => {
		vi.mocked(isWindows).mockReturnValue(true);
		settingsStore.state.shell = "C:\\Program Files\\Git\\bin\\bash.exe";
		mockTerminals.get.mockReturnValue({ tuicSession: "tuic-1" });
		mockAgentConfigs.getRunConfigs.mockReturnValue([
			{ name: "bash", command: "claude", args: [], env: { PROFILE: "a b" }, is_default: true },
		]);

		await useTerminalContextMenus(createOptions([{ type: "claude" }]) as never)
			.buildSidebarAgentMenuItems("/repo", "feature")[0]
			.action();

		expect(mockTerminals.update).toHaveBeenCalledWith(
			"new-term",
			expect.objectContaining({ pendingInitCommand: "env PROFILE='a b' claude" }),
		);
	});

	it("keeps registered actions and smart prompts in separate groups", () => {
		mockTerminals.state.activeId = "term-1";
		mockTerminals.get.mockReturnValue({ sessionId: "session-1", commandBlocks: [] });
		mockContextActions.getActions.mockReturnValue([{ id: "legacy", label: "Legacy", action: vi.fn() }]);
		mockContextActions.getContextActions.mockImplementation((_target: string, filter: { pluginId?: string }) =>
			filter.pluginId ? [{ id: "prompt", label: "Prompt", action: vi.fn() }] : [],
		);

		const items = useTerminalContextMenus(createOptions() as never).getContextMenuItems();

		expect(items.find((item) => item.label === "Actions")?.children?.map((item) => item.label)).toEqual(["Legacy"]);
		expect(items.find((item) => item.label === "Prompts")?.children?.map((item) => item.label)).toEqual(["Prompt"]);
	});

	// Catches: non-installed agents shown in the new-tab launcher.
	it("lists installed agents and omits missing agents in the new-tab launcher", async () => {
		vi.mocked(invoke).mockResolvedValueOnce({ claude: { path: "/usr/bin/claude", version: null } });
		const agentDetection = useAgentDetection();
		await agentDetection.detectAll();
		const items = await useTerminalContextMenus({
			...createOptions(),
			agentDetection,
		} as never).buildNewTabAgentMenuItems("/repo", "main");
		expect(items.find((item) => item.agentType === "claude")).toBeDefined();
		expect(items.find((item) => item.agentType === "codex")).toBeUndefined();
	});

	// Catches: an empty discovery result showing non-installed agents.
	it("shows no agents when discovery finds none installed", async () => {
		vi.mocked(invoke).mockResolvedValueOnce({});
		const agentDetection = useAgentDetection();
		await agentDetection.detectAll();
		const options = { ...createOptions(), agentDetection };
		const items = await useTerminalContextMenus(options as never).buildNewTabAgentMenuItems("/repo", "main");
		expect(items).toEqual([]);
	});

	// Catches: the empty discovery cache (pending or failed probe) claims every binary is missing.
	it("does not claim agent installation before discovery supplies evidence", async () => {
		const menus = useTerminalContextMenus(createOptions() as never);
		expect(await menus.buildNewTabAgentMenuItems("/repo", "main")).toEqual([]);
	});
});
