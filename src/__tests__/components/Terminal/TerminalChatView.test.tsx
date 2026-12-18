import { render } from "@solidjs/testing-library";
import { beforeEach, expect, it, vi } from "vitest";

vi.mock("../../../invoke", () => ({
	invoke: vi.fn(async () => ({ epoch: 0, nextSeq: 0, reset: true, updates: [], unknownRows: 0, malformedRows: 0 })),
	listen: vi.fn(async () => () => {}),
}));

import { TerminalChatView } from "../../../components/Terminal/TerminalChatView";
import { applySessionStateEvent } from "../../../hooks/useAgentPolling";
import { chatViewStore } from "../../../stores/chatView";
import { terminalsStore } from "../../../stores/terminals";

beforeEach(() => {
	chatViewStore.reset();
	for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
});

// Catches: confidently awaiting exported choices disappear from desktop PTY Chat.
it("desktop_terminal_chat_renders_active_native_choices", () => {
	const id = terminalsStore.add({
		sessionId: "sess-1",
		fontSize: 14,
		name: "t",
		cwd: "/repo",
		awaitingInput: null,
		agentType: "claude",
		agentSessionId: "uuid",
	});
	terminalsStore.setViewMode(id, "chat");
	applySessionStateEvent({
		session_id: "sess-1",
		state: {
			agent_type: "claude",
			awaiting_input: true,
			activity: "question",
			question_confident: true,
			question_text: "Pick a colour?",
			choice_prompt: {
				title: "Pick a colour?",
				options: [
					{ key: "1", label: "Red", highlighted: true, destructive: false },
					{ key: "2", label: "Green", highlighted: false, destructive: false },
					{ key: "3", label: "Blue", highlighted: false, destructive: false },
				],
			},
		},
	});
	const view = render(() => <TerminalChatView terminalId={id} sessionId="sess-1" />);
	expect(view.getByText("Pick a colour?")).toBeTruthy();
	expect(view.getByRole("button", { name: /Blue/ })).toBeTruthy();
});
