import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "../../invoke";
import { chatViewStore } from "../../stores/chatView";
import { rpc } from "../../transport";
import { SessionDetailScreen } from "../screens/SessionDetailScreen";
import type { SessionInfo } from "../useSessions";

vi.mock("../../invoke", () => ({ invoke: vi.fn(), listen: vi.fn(async () => () => {}) }));
vi.mock("../../transport", async (original) => ({
	...(await original<typeof import("../../transport")>()),
	rpc: vi.fn(async () => undefined),
	subscribeEvents: vi.fn(async () => () => {}),
}));
vi.mock("../components/OutputView", () => ({ OutputView: () => <div>Terminal output</div> }));
vi.mock("../useMobileVoice", () => ({
	useMobileVoice: () => ({ phase: () => null, available: () => false, armed: () => false, recording: () => false }),
}));

const message = (id: string, text: string, role = "agent") => ({
	sessionUpdate: `${role}_message_chunk`,
	messageId: id,
	content: { type: "text", text },
});
function setSnapshot(...updates: ReturnType<typeof message>[]) {
	vi.mocked(invoke).mockImplementation(async (command) => {
		if (command === "list_queued_agent_commands") return [];
		if (command === "chat_view_snapshot")
			return { epoch: 1, nextSeq: updates.length, reset: true, updates, unknownRows: 0, malformedRows: 0 };
		return undefined;
	});
}

beforeEach(() => {
	chatViewStore.reset();
	vi.clearAllMocks();
});
afterEach(() => {
	cleanup();
	vi.restoreAllMocks();
});

function mount(
	id: string,
	agentType = "claude",
	shellState: "idle" | "busy" = "busy",
	activity: "idle" | "busy" = shellState,
) {
	const [session, setSession] = createSignal<SessionInfo>({
		session_id: id,
		cwd: "/repo",
		worktree_path: null,
		worktree_branch: null,
		state: {
			agent_type: agentType,
			activity,
			shell_state: shellState,
			awaiting_input: false,
			rate_limited: false,
			last_activity_ms: 0,
			suggested_actions: ["Legacy one-click action", "Legacy alternative"],
		},
	});
	const onOpenFileLink = vi.fn();
	let wake: (() => void) | undefined;
	const view = render(() => (
		<SessionDetailScreen
			session={session()}
			sessionExists
			subscribeChatWake={(_id, callback) => {
				wake = callback;
				return () => {};
			}}
			onBack={() => {}}
			onOpenFiles={() => {}}
			onOpenFileLink={onOpenFileLink}
		/>
	));
	return {
		...view,
		onOpenFileLink,
		wake: () => wake?.(),
		awaitInput: () => setSession((info) => ({ ...info, state: { ...info.state!, awaiting_input: true } })),
	};
}

// Catches: the mobile chip writes/submits directly or the old CLI chips remain active in Chat.
it("fills mobile CommandInput, then queues only the edited text on explicit Send", async () => {
	setSnapshot(message("answer", "Ready.\n\nsuggest: [ Review changes | Explain tests ]"));
	const view = mount("mobile-suggestion-draft");
	expect(view.getByRole("button", { name: "Legacy one-click action" })).toBeVisible();
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	const button = await view.findByRole("button", { name: "Review changes" });
	expect(view.queryByRole("button", { name: "Legacy one-click action" })).toBeNull();
	const editor = view.getByRole<HTMLTextAreaElement>("textbox");
	fireEvent.input(editor, { target: { value: "Old draft" } });
	fireEvent.click(button);
	expect(editor.value).toBe("Review changes");
	expect(editor).toHaveFocus();
	expect(rpc).not.toHaveBeenCalledWith("write_pty", expect.anything());
	expect(rpc).not.toHaveBeenCalledWith("enqueue_agent_command", expect.anything());
	fireEvent.input(editor, { target: { value: "Review only the changed tests" } });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await waitFor(() =>
		expect(rpc).toHaveBeenCalledWith(
			"enqueue_agent_command",
			expect.objectContaining({ sessionId: "mobile-suggestion-draft", text: "Review only the changed tests" }),
		),
	);
	expect(rpc).not.toHaveBeenCalledWith("write_pty", expect.anything());
});

// Catches: the composer queues behind busy shell output while the host says the agent is idle (#3281-3a0d).
it("sends to an idle agent even while its shell prints", async () => {
	setSnapshot(message("answer", "Ready."));
	const view = mount("mobile-idle-agent-busy-shell", "claude", "busy", "idle");
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	const editor = await view.findByRole<HTMLTextAreaElement>("textbox");
	fireEvent.input(editor, { target: { value: "Run the tests" } });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await waitFor(() =>
		expect(rpc).toHaveBeenCalledWith("write_pty", { sessionId: "mobile-idle-agent-busy-shell", data: "\r" }),
	);
	await waitFor(() => expect(editor.value).toBe(""));
	expect(rpc).not.toHaveBeenCalledWith("enqueue_agent_command", expect.anything());
});

// Catches: the phone still shows a sent prompt as Pending when a legacy notice changes its native echo.
it("reconciles an attached child notice after a missed wake without submitting again", async () => {
	const sessionId = "mobile-codex-notice-receipt";
	const prompt = "Review the synthetic test suite.";
	const notice = "[TUIC] child agent 1234abcd is now idle";
	const completion = message("callback", "BG DONE exit=0 log=fixture", "user");
	const idleNotice = message("notice", notice, "user");
	const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
	const prior = message("prior", "Ready for input.");
	setSnapshot(prior);
	const view = mount(sessionId, "codex", "idle");
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	await view.findByText("Ready for input.");
	const editor = view.getByRole<HTMLTextAreaElement>("textbox");
	fireEvent.input(editor, { target: { value: prompt } });
	fireEvent.click(view.getByRole("button", { name: "Send" }));
	await waitFor(() => expect(editor.value).toBe(""));
	await view.findByLabelText("Pending prompt");

	// TUIC's snapshot transport: unrelated receipts do not acknowledge this send.
	const unrelated = message("unrelated", `Different request: ${prompt}`, "user");
	setSnapshot(prior, completion, idleNotice, unrelated);
	view.wake();
	await view.findByText("BG DONE exit=0 log=fixture");
	expect(view.getByLabelText("Pending prompt")).toHaveTextContent(prompt);

	// The foreground catch-up reads the receipt even though the wake was missed.
	visibility.mockReturnValue("hidden");
	document.dispatchEvent(new Event("visibilitychange"));
	const changedEcho = `${notice}${prompt}`;
	setSnapshot(prior, completion, idleNotice, unrelated, message("receipt", changedEcho, "user"));
	view.wake();
	expect(view.queryByText(changedEcho)).toBeNull();
	visibility.mockReturnValue("visible");
	document.dispatchEvent(new Event("visibilitychange"));
	await view.findByText(changedEcho);
	expect(view.queryByLabelText("Pending prompt")).toBeNull();

	fireEvent.click(view.getByRole("tab", { name: "CLI" }));
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	expect(await view.findAllByText(changedEcho)).toHaveLength(1);
	expect(view.queryByLabelText("Pending prompt")).toBeNull();
	expect(editor.value).toBe("");
	const writes = vi.mocked(rpc).mock.calls.filter(([command]) => command === "write_pty");
	expect(writes.map(([, args]) => args)).toEqual([
		{ sessionId, data: "\x15" },
		{ sessionId, data: prompt },
		{ sessionId, data: "\r" },
	]);
	expect(rpc).not.toHaveBeenCalledWith("enqueue_agent_command", expect.anything());
});

// Catches: stale reply buttons bleeding into the next turn or displacing a native question.
it("keeps replies on their own turn and yields to native input", async () => {
	const first = message("first", "First answer.\n\nsuggest: [ Old follow-up | Old alternative ]");
	const next = message("next", "Next question", "user");
	setSnapshot(first, next);
	const view = mount("mobile-suggestion-scope");
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	await view.findByText("Next question");
	expect(view.queryByRole("button", { name: "Old follow-up" })).toBeNull();
	setSnapshot(first, next, message("second", "Second answer.\n\nsuggest: [ New follow-up | New alternative ]"));
	view.wake();
	await view.findByRole("button", { name: "New follow-up" });
	view.awaitInput();
	expect(view.queryByRole("button", { name: "New follow-up" })).toBeNull();
	expect(view.getByRole("button", { name: "Yes" })).toBeVisible();
});

// Catches: mobile Chat links rendering but never dispatching through session file navigation.
it("opens a Markdown transcript link at the recorded line without routing source files", async () => {
	setSnapshot(message("answer", "Read [the guide](docs/guide.md:12) and [the source](src/index.ts:2)."));
	const view = mount("mobile-transcript-link");
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	fireEvent.click(await view.findByRole("link", { name: "the guide" }));
	expect(view.onOpenFileLink).toHaveBeenCalledExactlyOnceWith("docs/guide.md:12", 12);
	fireEvent.click(view.getByRole("link", { name: "the source" }));
	await waitFor(() => expect(view.queryByRole("link", { name: "the source" })).toBeNull());
	expect(view.onOpenFileLink).toHaveBeenCalledTimes(1);
});

// Catches: the file-link callback declines a #fragment, and the renderer then removes the
// anchor from the answer instead of keeping heading navigation local.
it("keeps an in-answer heading link instead of routing it as a file", async () => {
	setSnapshot(message("answer", "See [the details](#details)."));
	const view = mount("mobile-transcript-heading");
	fireEvent.click(view.getByRole("tab", { name: "Chat" }));
	fireEvent.click(await view.findByRole("link", { name: "the details" }));
	await new Promise((resolve) => setTimeout(resolve, 20));
	expect(view.getByRole("link", { name: "the details" })).toBeTruthy();
	expect(view.onOpenFileLink).not.toHaveBeenCalled();
});
