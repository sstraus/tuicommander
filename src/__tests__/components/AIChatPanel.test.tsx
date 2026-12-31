// @vitest-environment jsdom
//
// The panel renders an agent's answer through ContentRenderer, whose DOMPurify
// pass needs a complete NodeIterator; happy-dom's is not.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanupToasts } from "../helpers/toasts";

const { mockDetachPanel, mockReattachPanel, mockClosePanel } = vi.hoisted(() => ({
	mockDetachPanel: vi.fn().mockResolvedValue(undefined),
	mockReattachPanel: vi.fn().mockResolvedValue(undefined),
	mockClosePanel: vi.fn().mockResolvedValue(undefined),
}));

const { mockWriteClipboard, mockOpenFile, mockOpenUrl, mockAddVirtual } = vi.hoisted(() => ({
	mockAddVirtual: vi.fn(),
	mockWriteClipboard: vi.fn().mockResolvedValue(undefined),
	mockOpenFile: vi.fn(),
	mockOpenUrl: vi.fn(),
}));
const { mockSetFolderRoot, mockShowFileBrowser } = vi.hoisted(() => ({
	mockSetFolderRoot: vi.fn(),
	mockShowFileBrowser: vi.fn(),
}));

vi.mock("../../stores/mdTabs", () => ({ mdTabsStore: { addVirtual: mockAddVirtual } }));

vi.mock("../../utils/clipboard", () => ({ writeClipboard: mockWriteClipboard }));
vi.mock("../../utils/filePreview", () => ({ openTerminalFilePath: mockOpenFile }));
vi.mock("../../utils/openUrl", () => ({ handleOpenUrl: mockOpenUrl }));

vi.mock("@tauri-apps/api/core", () => ({
	invoke: vi.fn().mockResolvedValue(undefined),
	Channel: vi.fn(),
	convertFileSrc: (path: string) => path,
}));

vi.mock("@tauri-apps/api/event", () => ({
	listen: vi.fn().mockResolvedValue(vi.fn()),
	emit: vi.fn().mockResolvedValue(undefined),
	emitTo: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@tauri-apps/api/webviewWindow", () => ({
	getCurrentWebviewWindow: () => ({ listen: (...args: Parameters<typeof listen>) => listen(...args) }),
}));

vi.mock("../../hooks/initPanelWindow", () => ({ initPanelWindow: vi.fn().mockResolvedValue(undefined) }));

vi.mock("../../panelRouter", () => ({
	detachPanel: mockDetachPanel,
	reattachPanel: mockReattachPanel,
	closePanel: mockClosePanel,
}));

vi.mock("../../stores/ui", () => ({
	uiStore: {
		state: { detachedPanels: {} },
		isDetached: vi.fn(() => false),
		setDetached: vi.fn(),
		clearDetached: vi.fn(),
		setAiChatPanelMeasuredWidth: vi.fn(),
		setFileBrowserExternalRoot: mockSetFolderRoot,
		setFileBrowserPanelVisible: mockShowFileBrowser,
	},
}));

vi.mock("../../transport", () => ({
	subscribeEvents: vi.fn(async () => () => {}),
	isTauri: () => true,
	owningConnectionFor: () => undefined,
	rpc: vi.fn(async () => ({})),
}));

// Whether an ego binary is configured is the one setting this panel reads, and
// criterion 9 turns on it being readable as "not configured" rather than as an
// empty string nobody checked.
const settings = vi.hoisted(() => ({ egoExecutable: "/usr/local/bin/ego", defaultFontSize: 13 }));

vi.mock("../../stores/settings", async () => {
	const { createSignal } = await import("solid-js");
	const [executable, setExecutable] = createSignal(settings.egoExecutable);
	Object.defineProperty(settings, "egoExecutable", { get: executable, set: setExecutable });
	return {
		settingsStore: {
			state: settings,
			isAiChatEnabled: () => true,
			setEgoExecutable: (path: string) => {
				settings.egoExecutable = path;
			},
			isAcpConfigured: () => settings.egoExecutable.trim().length > 0,
		},
	};
});

// The client is the IPC boundary and the only thing mocked below it: the store,
// the transcript projection and every reducer between them are the real ones,
// so a test that passes proves the panel reads what the wire actually carries.
const client = vi.hoisted(() => ({
	openConversation: vi.fn(),
	connect: vi.fn(),
	reconnect: vi.fn(),
	disconnect: vi.fn(),
	newSession: vi.fn(),
	loadSession: vi.fn(),
	closeSession: vi.fn(),
	listSessions: vi.fn(),
	prompt: vi.fn(),
	cancel: vi.fn(),

	answerPermission: vi.fn(),
	cancelPermission: vi.fn(),
	answerElicitation: vi.fn(),
	setConfigOption: vi.fn(),
	pause: vi.fn(),
	resumeTurn: vi.fn(),
	compact: vi.fn(),
	retryProvider: vi.fn(),
	forkSession: vi.fn(),
	deleteSession: vi.fn(),
}));

vi.mock("../../services/acpClient", () => ({ acpClient: client }));

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AIChatPanel } from "../../components/AIChatPanel/AIChatPanel";
import { aiChatDraft } from "../../components/AIChatPanel/draft";
import { resetAcpChatBindings } from "../../components/AIChatPanel/useAcpChat";
import { acpStore } from "../../stores/acp";
import { acpTranscript } from "../../stores/acpTranscript";
import { activityStore } from "../../stores/activityStore";
import { aiChatTabs } from "../../stores/aiChatTabs";
import type {
	AcpAttachmentSnapshot,
	AcpClientEvent,
	AcpConnectionSnapshot,
	AcpSessionConfigOption,
} from "../../types/acp";
import { recordedConfig } from "../fixtures/recordedConfig";

const ROOT = "/repo/tuicommander";
/** Where every chat runs: the whole workspace, never one repository. */
const CHAT_ROOT = "/srv/chat-workspace";
const CONNECTION = "01932d5e-0000-7000-8000-0000000000c1";
const SESSION = "01932d5e-0000-7000-8000-0000000000aa";
const SECOND_SESSION = "01932d5e-0000-7000-8000-0000000000bb";
let supportsImages = false;
let supportsFork = false;
let supportsDelete = false;

const MODEL_OPTION: AcpSessionConfigOption = {
	configId: "model",
	name: "Model",
	type: "select",
	currentValue: "opus",
	options: [
		{ value: "opus", name: "Opus" },
		{ value: "sonnet", name: "Sonnet" },
	],
};

function attachment(overrides: Partial<AcpAttachmentSnapshot> = {}): AcpAttachmentSnapshot {
	return {
		sessionId: SESSION,
		state: "idle",
		cwd: ROOT,
		additionalDirectories: [],
		configOptions: [MODEL_OPTION],
		usage: null,
		activeTurn: null,
		pendingPermissionIds: [],
		pendingElicitationIds: [],
		...overrides,
	};
}

function snapshot(overrides: Partial<AcpConnectionSnapshot> = {}): AcpConnectionSnapshot {
	return {
		connectionId: CONNECTION,
		generation: 1,
		state: "ready",
		agentInfo: { name: "ego", version: "0.1.0" },
		capabilities: {
			protocol: 1,
			load: true,
			list: true,
			resume: true,
			fork: supportsFork,
			delete: supportsDelete,
			close: true,
			additionalDirectories: true,
			promptImage: supportsImages,
			promptAudio: false,
			promptEmbeddedContext: false,
			mcpStdio: false,
			mcpSse: false,
			mcpAcp: false,
			clientFormElicitation: true,
			clientBooleanConfig: false,
			egoHoldVersion: 1,
			egoCompactVersion: 1,
		},
		attachments: [],
		earliestSequence: 1,
		latestSequence: 1,
		settlement: null,
		...overrides,
	};
}

/** Mirror acpClient.newSession: its successful result includes a refreshed
 * snapshot retaining the connection's other attachments. */
async function openSession(session: string): Promise<string> {
	const current = acpStore.connection(CONNECTION)?.attachments ?? [];
	acpStore.applySnapshot(
		snapshot({
			attachments: [...current.filter((row) => row.sessionId !== session), attachment({ sessionId: session })],
		}),
	);
	return session;
}

let sequence = 0;

/** One event frame, as the stream would deliver it. */
function feed(event: AcpClientEvent, sessionId: string | null = SESSION, turnId: string | null = null): void {
	sequence += 1;
	const frame = {
		kind: "event" as const,
		connectionId: CONNECTION,
		generation: 1,
		sequence,
		sessionId,
		turnId,
		event,
	};
	acpStore.applyFrame(CONNECTION, frame);
	acpTranscript.applyFrame(frame);
}

/** Let the panel's connect-then-open-session chain settle. */
async function settle(): Promise<void> {
	for (let turn = 0; turn < 6; turn += 1) await Promise.resolve();
	await new Promise((resolve) => setTimeout(resolve, 0));
}

/** Open the panel without waiting for its automatic attachment. */
function renderIdlePanel() {
	return render(() => <AIChatPanel visible={true} repoPath={ROOT} onClose={() => {}} />);
}

beforeAll(() => activityStore.hydrate());

beforeEach(() => {
	vi.clearAllMocks();
	window.history.replaceState(null, "", "/");
	vi.mocked(invoke).mockImplementation(async (command) => {
		if (command === "load_config") return recordedConfig({ ai_chat_sessions: {} });
		if (command === "acp_workspace_root") return CHAT_ROOT;
		return undefined;
	});
	sequence = 0;
	supportsImages = false;
	supportsFork = false;
	supportsDelete = false;
	settings.egoExecutable = "/usr/local/bin/ego";
	acpStore.reset();
	acpTranscript.reset();
	resetAcpChatBindings();
	localStorage.clear();
	aiChatTabs.resetMemory();
	aiChatDraft.reset();

	client.connect.mockImplementation(async () => {
		const opened = snapshot();
		acpStore.applySnapshot(opened);
		acpStore.markStreaming(CONNECTION);
		return opened;
	});
	client.newSession.mockImplementation(() => openSession(SESSION));
	client.listSessions.mockResolvedValue({ sessions: [], nextCursor: null });
	// A replacement is a fresh process: nothing is attached until it loads.
	client.reconnect.mockImplementation(async () => {
		const opened = snapshot();
		acpStore.applySnapshot(opened);
		acpStore.markStreaming(CONNECTION);
		return opened;
	});
	for (const method of [
		"disconnect",
		"loadSession",
		"closeSession",
		"cancel",
		"answerPermission",
		"cancelPermission",
		"answerElicitation",
		"setConfigOption",
		"pause",
		"resumeTurn",
		"compact",
	] as const) {
		client[method].mockResolvedValue(undefined);
	}
	client.prompt.mockResolvedValue("turn-1");
});

afterEach(() => {
	cleanup();
	aiChatDraft.reset();
	cleanupToasts();
});
describe("AIChatPanel: parallel tabs", () => {
	function restoreTabs(): void {
		aiChatTabs.add("global", SESSION);
		aiChatTabs.add("global", SECOND_SESSION);
		aiChatTabs.add("global", SESSION);
		aiChatTabs.resetMemory();
	}

	function selectTab(container: HTMLElement, session: string): void {
		(container.querySelector(`button[data-chat-session="${session}"]`) as HTMLButtonElement).click();
	}

	// Catches: goals rendered as worklist steps or leaking between selected tabs.
	it("renders the selected conversation goal separately from its worklist", async () => {
		restoreTabs();
		client.loadSession.mockImplementation(async (_id, session) => {
			await openSession(session);
		});
		const { container } = renderIdlePanel();
		await settle();
		selectTab(container, SESSION);
		await settle();
		feed({
			kind: "sessionUpdate",
			update: {
				sessionUpdate: "plan_update",
				plan: {
					type: "items",
					planId: "p1",
					entries: [{ content: "Check the artifact", priority: "medium", status: "in_progress" }],
				},
			},
		});
		feed({
			kind: "sessionUpdate",
			update: {
				sessionUpdate: "session_info_update",
				_meta: {
					"it.straus.ego/objective": "Verify the fixture artifact",
					"it.straus.ego/goalId": "01a22153-722b-7493-828f-0027690f3f5d",
					"it.straus.ego/goalState": "active",
					"it.straus.ego/goalStop": "goal check returned an invalid verdict",
					"it.straus.ego/goalContinuationTurns": 0,
					"it.straus.ego/goalStatus": "stopped",
				},
			},
		});
		const goal = container.querySelector('[role="status"][aria-label="Goal"]');
		expect(goal?.textContent).toContain("Verify the fixture artifact");
		expect(goal?.textContent).toContain("goal check returned an invalid verdict");
		expect(goal?.textContent).not.toContain("Check the artifact");
		expect([...container.querySelectorAll("li")].some((item) => item.textContent?.includes("Check the artifact"))).toBe(
			true,
		);
		const goalButton = [...container.querySelectorAll("button")].find(
			(button) => button.textContent?.trim() === "Hide goal",
		)!;
		goalButton.click();
		expect(container.querySelector('[role="status"][aria-label="Goal"]')).toBeNull();
		expect(goalButton.textContent).toContain("Show goal");
		goalButton.click();
		expect(container.querySelector('[role="status"][aria-label="Goal"]')?.textContent).toContain(
			"Verify the fixture artifact",
		);
		selectTab(container, SECOND_SESSION);
		await settle();
		expect(container.querySelector('[role="status"][aria-label="Goal"]')).toBeNull();
		expect(container.textContent).not.toContain("Check the artifact");
	});
});

describe("AIChatPanel: Stop", () => {
	const TURN = "01932d5e-0000-7000-8000-0000000000a1";
	const stop = (container: HTMLElement) => container.querySelector('button[aria-label="Stop"]');

	// Catches: a Stop button that stays visible with no turn to stop.
	it.each<AcpClientEvent>([
		{ kind: "turnSettled", stopReason: "end_turn", usage: null },
		{ kind: "turnSettled", stopReason: "cancelled", usage: null },
		{ kind: "turnFailed", message: "overflow", state: "idle" },
	])("shows Stop only while a turn runs, then $kind", async (end) => {
		const { container } = renderIdlePanel();
		await settle();
		expect(container.querySelector('button[aria-label="Send"]')).not.toBeNull();
		expect(stop(container)).toBeNull();
		feed({ kind: "turnStarted" }, SESSION, TURN);
		expect(stop(container)).not.toBeNull();
		feed(end, SESSION, TURN);
		expect(stop(container)).toBeNull();
	});
});
