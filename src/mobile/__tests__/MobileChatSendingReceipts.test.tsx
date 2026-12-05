// @vitest-environment jsdom
import { cleanup, fireEvent, render, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { aiChatDraft } from "../../components/AIChatPanel/draft";
import { resetAcpChatBindings } from "../../components/AIChatPanel/useAcpChat";
import { invoke } from "../../invoke";
import { acpStore } from "../../stores/acp";
import { acpTranscript } from "../../stores/acpTranscript";
import { aiChatTabs } from "../../stores/aiChatTabs";
import type { AcpAttachmentSnapshot, AcpConnectionSnapshot, AcpQueuedPrompt } from "../../types/acp";
import MobileApp from "../MobileApp";

const ROOT = "/workspace";
const CONNECTION = "connection";
const SESSION = "owning-chat";
const OTHER = "other-chat";
const MESSAGE = "Review the screenshot";
const { client } = vi.hoisted(() => ({
	client: { connect: vi.fn(), loadSession: vi.fn(), listSessions: vi.fn(), prompt: vi.fn(), cancel: vi.fn() },
}));
vi.mock("../../services/acpClient", () => ({ acpClient: client }));
vi.mock("../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../transport")>()),
	isTauri: () => false,
	rpc: vi.fn(async (command: string) => (command === "load_config" ? { ego_executable: "/tools/ego" } : [])),
	subscribeEvents: vi.fn(async () => () => {}),
}));
vi.mock("../../invoke", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../invoke")>()),
	listen: vi.fn(async () => () => {}),
	invoke: vi.fn(async (command: string) => {
		if (command === "load_config") return { ego_executable: "/tools/ego" };
		if (command === "acp_message_reactions") return {};
		if (command === "ai_chat_selection") return { workspace: ROOT, sessionId: SESSION };
		return undefined;
	}),
}));
vi.mock("../../stores/ideas", () => ({ ideasStore: { hydrate: vi.fn() } }));
vi.mock("../mobileTheme", () => ({ loadMobileTheme: vi.fn(async () => "commander") }));
vi.mock("../useMobileNotifications", () => ({ useMobileNotifications: vi.fn() }));
vi.mock("../useVersionCheck", () => ({
	useVersionCheck: () => ({ updateAvailable: () => false, applyUpdate: vi.fn() }),
}));
vi.mock("../../components/McpConfirmHost/McpConfirmHost", () => ({ McpConfirmHost: () => <div /> }));
// The unrelated workflow overlay is lazy and would leave its import in flight during teardown.
vi.mock("../../components/WorkflowDesigner/WorkflowApprovalHost", () => ({ WorkflowApprovalHost: () => null }));
vi.mock("../../stores/appLogger", () => ({
	appLogger: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
}));

function attachment(sessionId: string, queuedPrompts: AcpQueuedPrompt[] = []): AcpAttachmentSnapshot {
	return {
		sessionId,
		state: "idle",
		cwd: ROOT,
		additionalDirectories: [],
		configOptions: [],
		usage: null,
		activeTurn: null,
		queuedPrompts,
		pendingPermissionIds: [],
		pendingElicitationIds: [],
	};
}

function applyHostSnapshot(queuedPrompts?: AcpQueuedPrompt[]): AcpConnectionSnapshot {
	const snapshot: AcpConnectionSnapshot = {
		connectionId: CONNECTION,
		generation: 1,
		state: "ready",
		agentInfo: { name: "ego", version: "test" },
		capabilities: {
			protocol: 2,
			load: true,
			list: true,
			resume: true,
			fork: false,
			delete: false,
			close: true,
			additionalDirectories: true,
			promptImage: true,
			promptAudio: false,
			promptEmbeddedContext: false,
			mcpStdio: false,
			mcpHttp: true,
			mcpSse: false,
			mcpAcp: false,
			clientFormElicitation: true,
			clientBooleanConfig: false,
			egoHoldVersion: null,
			egoCompactVersion: null,
		},
		attachments: [attachment(SESSION, queuedPrompts), attachment(OTHER)],
		earliestSequence: 1,
		latestSequence: 1,
		settlement: null,
	};
	acpStore.applySnapshot(snapshot);
	acpStore.markStreaming(CONNECTION);
	return snapshot;
}

function deferredAdmission() {
	let accept!: (turnId: string) => void;
	let refuse!: (failure: Error) => void;
	const promise = new Promise<string>((resolve, reject) => {
		accept = resolve;
		refuse = reject;
	});
	return { promise, accept, refuse };
}

beforeAll(async () => {
	await import("../screens/MobileChatScreen");
}, 60_000);

function acceptPrompt(key: string, turnId: string): void {
	acpStore.applyFrame(CONNECTION, {
		kind: "event",
		connectionId: CONNECTION,
		generation: 1,
		sequence: 2,
		sessionId: SESSION,
		turnId,
		event: { kind: "promptAccepted", messageId: turnId, idempotencyKey: key },
	});
}

afterEach(() => {
	cleanup();
	vi.useRealTimers();
	client.prompt.mockReset();
	client.cancel.mockClear();
	vi.mocked(invoke).mockClear();
	aiChatDraft.reset();
	acpStore.reset();
	acpTranscript.reset();
	resetAcpChatBindings();
	localStorage.clear();
	aiChatTabs.resetMemory();
});

async function openChat() {
	history.replaceState(null, "", "/mobile");
	client.connect.mockImplementation(async () => applyHostSnapshot());
	client.listSessions.mockResolvedValue({
		sessions: [
			{ sessionId: SESSION, cwd: ROOT },
			{ sessionId: OTHER, cwd: ROOT },
		],
		nextCursor: null,
	});
	const view = render(() => <MobileApp />);
	const goChat = async () => {
		fireEvent.click(await view.findByRole("button", { name: /^Chat$/ }));
	};
	const goSessions = () => fireEvent.click(view.getByRole("button", { name: /^Sessions$/ }));
	await goChat();
	await view.findByRole("combobox", { name: "Conversation" });
	return { ...view, goChat, goSessions };
}

// Catches: tab unmount discards a pending receipt, a foreign conversation displays it,
// or a turn witnessed while Chat is hidden does not discharge it.
it("keeps pending admission in its original conversation across MobileApp tabs until confirmed", async () => {
	const view = await openChat();
	const admission = deferredAdmission();
	client.prompt.mockReturnValueOnce(admission.promise);
	fireEvent.input(view.getByPlaceholderText("Message ego..."), { target: { value: MESSAGE } });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await waitFor(() => expect(client.prompt).toHaveBeenCalledTimes(1));
	const receipt = () => view.getByLabelText("Chat transcript");
	expect(receipt().textContent).toContain(MESSAGE);
	view.goSessions();
	await view.goChat();
	await view.findByRole("combobox", { name: "Conversation" });
	expect(receipt().textContent).toContain(MESSAGE);
	const conversation = () => view.getByRole("combobox", { name: "Conversation" });
	await view.findByRole("option", { name: OTHER });
	fireEvent.change(conversation(), { target: { value: OTHER } });
	await waitFor(() =>
		expect(invoke).toHaveBeenCalledWith("select_ai_chat_conversation", { sessionId: OTHER, replacing: undefined }),
	);
	expect(view.container.querySelector('[data-delivery]:not([data-delivery="confirmed"])')).toBeNull();
	fireEvent.change(conversation(), { target: { value: SESSION } });
	await waitFor(() => expect(receipt().textContent).toContain(MESSAGE));
	view.goSessions();
	applyHostSnapshot([{ turnId: "admitted", summary: MESSAGE }]);
	admission.accept("admitted");
	acceptPrompt(client.prompt.mock.calls[0][6], "admitted");
	await view.goChat();
	await waitFor(() =>
		expect(view.container.querySelector('[data-delivery]:not([data-delivery="confirmed"])')).toBeNull(),
	);
	expect(view.container.querySelector('[data-delivery="confirmed"]')?.textContent).toContain(MESSAGE);
	expect(client.prompt).toHaveBeenCalledTimes(1);
});

// Catches: a refusal after leaving Chat loses its attachment or retry key, or remount resends it.
it("recovers a refused send after mobile navigation only on explicit retry", async () => {
	const view = await openChat();
	const admission = deferredAdmission();
	const retry = deferredAdmission();
	client.prompt.mockReturnValueOnce(admission.promise).mockReturnValueOnce(retry.promise);
	const input = view.getByPlaceholderText("Message ego...");
	const file = new File(["png"], "sample.png", { type: "image/png" });
	fireEvent.input(input, { target: { value: MESSAGE } });
	fireEvent.paste(input, { clipboardData: { items: [{ type: file.type, getAsFile: () => file }] } });
	await view.findByRole("button", { name: "Remove pasted image" });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await waitFor(() => expect(client.prompt).toHaveBeenCalledTimes(1));
	view.goSessions();
	admission.refuse(new Error("Admission refused"));
	await view.goChat();
	const retryButton = await view.findByRole("button", { name: `Retry sending ${MESSAGE}` });
	const refusedBubble = retryButton.closest('[data-delivery="failed"]');
	if (!(refusedBubble instanceof HTMLElement)) throw new Error("Retry is outside the refused message bubble");
	const image = within(refusedBubble).getByRole("img", { name: "Attached image" });
	expect(image.getAttribute("src")).toBe("data:image/png;base64,cG5n");
	expect(client.prompt).toHaveBeenCalledTimes(1);
	fireEvent.click(retryButton);
	await waitFor(() => expect(client.prompt).toHaveBeenCalledTimes(2));
	const [original, retried] = client.prompt.mock.calls;
	expect(original).toEqual([
		CONNECTION,
		SESSION,
		MESSAGE,
		[{ type: "image", mimeType: "image/png", data: "cG5n" }],
		null,
		[],
		expect.any(String),
	]);
	expect(retried).toEqual(original);
	applyHostSnapshot([{ turnId: "retried", summary: MESSAGE }]);
	retry.accept("retried");
	acceptPrompt(retried[6], "retried");
	await waitFor(() =>
		expect(view.container.querySelector('[data-delivery]:not([data-delivery="confirmed"])')).toBeNull(),
	);
});

// Catches: the already-observed shared turn consumes both held receipts before either is admitted.
it.each(["withdrawn", "admitted"])("keeps each held prompt until its own admission result: %s", async (result) => {
	const view = await openChat();
	const first = "First held request";
	const second = "Second held request";
	applyHostSnapshot([{ turnId: "shared-turn", summary: "Unrelated turn" }]);
	client.prompt.mockResolvedValue("shared-turn");
	for (const text of [first, second]) {
		fireEvent.input(view.getByPlaceholderText("Message ego..."), { target: { value: text } });
		fireEvent.click(view.getByRole("button", { name: "Send" }));
	}
	await waitFor(() => expect(client.prompt).toHaveBeenCalledTimes(2));
	await Promise.resolve();
	const receipt = () => within(view.getByLabelText("Chat transcript"));
	expect(receipt().getByText(first)).toBeTruthy();
	expect(receipt().getByText(second)).toBeTruthy();
	const [firstKey, secondKey] = client.prompt.mock.calls.map((call) => call[6] as string);
	expect(firstKey).not.toBe(secondKey);
	const outcome = (key: string) =>
		result === "withdrawn"
			? ({ kind: "promptRefused", message: "Request cancelled", code: -32800, idempotencyKey: key } as const)
			: ({ kind: "promptAccepted", messageId: `message-${key}`, idempotencyKey: key } as const);
	let sequence = 1;
	const deliver = (sessionId: string, key: string) => {
		acpStore.applyFrame(CONNECTION, {
			kind: "event",
			connectionId: CONNECTION,
			generation: 1,
			sequence: ++sequence,
			sessionId,
			turnId: "shared-turn",
			event: outcome(key),
		});
	};
	deliver(OTHER, firstKey);
	expect(receipt().getByText(first)).toBeTruthy();
	deliver(SESSION, firstKey);
	expect(receipt().getByText(second)).toBeTruthy();
	if (result === "withdrawn") {
		expect(receipt().getByRole("button", { name: `Retry sending ${first}` })).toBeTruthy();
		expect(receipt().queryByRole("button", { name: `Retry sending ${second}` })).toBeNull();
	} else expect(view.container.querySelector('[data-delivery="confirmed"]')?.textContent).toContain(first);
	deliver(SESSION, secondKey);
	if (result === "withdrawn") {
		fireEvent.click(receipt().getByRole("button", { name: `Retry sending ${second}` }));
		await waitFor(() => expect(client.prompt).toHaveBeenCalledTimes(3));
		expect(client.prompt.mock.calls[2]).toEqual(client.prompt.mock.calls[1]);
	} else {
		expect(view.container.querySelector('[data-delivery]:not([data-delivery="confirmed"])')).toBeNull();
		expect(client.prompt).toHaveBeenCalledTimes(2);
	}
});

// Catches: an old host or a gap past the admission event traps a pending row,
// or a local dismissal acts as a resend, cancellation, or implicit confirmation.
it("keeps an unconfirmed receipt after an unkeyed outcome and resync until explicitly dismissed", async () => {
	const view = await openChat();
	client.prompt.mockResolvedValueOnce("shared-turn");
	vi.useFakeTimers();
	fireEvent.input(view.getByPlaceholderText("Message ego..."), { target: { value: MESSAGE } });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await vi.advanceTimersByTimeAsync(0);
	const warning = "Delivery not confirmed. Dismissal does not cancel the send.";
	await vi.advanceTimersByTimeAsync(29_999);
	const waiting = within(view.getByLabelText("Chat transcript"));
	expect(waiting.getByText("Sending…")).toBeTruthy();
	expect(waiting.queryByText(warning)).toBeNull();
	acpStore.applyFrame(CONNECTION, {
		kind: "event",
		connectionId: CONNECTION,
		generation: 1,
		sequence: 2,
		sessionId: SESSION,
		turnId: "shared-turn",
		event: { kind: "promptAccepted", messageId: "unkeyed" },
	});
	acpTranscript.applyFrame({
		kind: "event",
		connectionId: CONNECTION,
		generation: 1,
		sequence: 3,
		sessionId: SESSION,
		turnId: "shared-turn",
		event: {
			kind: "sessionUpdate",
			update: {
				sessionUpdate: "user_message",
				messageId: "unkeyed",
				content: [{ type: "text", text: "A recorded message without a matching receipt" }],
			},
		},
	});
	expect(waiting.queryByText("A recorded message without a matching receipt")).toBeNull();

	acpStore.applyFrame(CONNECTION, {
		kind: "gap",
		connectionId: CONNECTION,
		code: "stream_gap",
		message: "Journal window missed",
		sessionId: null,
		operation: null,
		retryable: true,
	});
	applyHostSnapshot();
	view.goSessions();
	await vi.advanceTimersByTimeAsync(1);
	vi.useRealTimers();
	await view.goChat();
	const receipt = within(await view.findByLabelText("Chat transcript"));
	expect(receipt.queryByText(MESSAGE)).toBeNull();
	const original = receipt.getByText("View original submission");
	fireEvent.click(original);
	await waitFor(() => expect(receipt.getByText(MESSAGE)).toBeTruthy());
	original.focus();
	acpTranscript.applyFrame({
		kind: "event",
		connectionId: CONNECTION,
		generation: 1,
		sequence: 4,
		sessionId: SESSION,
		turnId: "shared-turn",
		event: {
			kind: "sessionUpdate",
			update: {
				sessionUpdate: "agent_message",
				messageId: "agent-update",
				content: [{ type: "text", text: "A new reply while the receipt is open" }],
			},
		},
	});
	expect(receipt.getByText("A new reply while the receipt is open")).toBeTruthy();
	expect(receipt.getByText(MESSAGE)).toBeTruthy();
	expect(document.activeElement).toBe(original);

	expect(receipt.getByText("A recorded message without a matching receipt")).toBeTruthy();
	expect(receipt.getByText(warning)).toBeTruthy();
	expect(receipt.queryByRole("button", { name: /retry sending/i })).toBeNull();
	fireEvent.click(receipt.getByRole("button", { name: `Dismiss receipt for ${MESSAGE}` }));
	expect(view.container.querySelector('[data-delivery]:not([data-delivery="confirmed"])')).toBeNull();
	expect(client.prompt).toHaveBeenCalledTimes(1);
	expect(client.cancel).not.toHaveBeenCalled();
});
