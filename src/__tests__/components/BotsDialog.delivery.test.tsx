// @vitest-environment jsdom
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { BotsDialog } from "../../components/Bots/BotsDialog";
import type { AcpStreamFrame } from "../../types/acp";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

const frame = (sequence: number, event: unknown): AcpStreamFrame =>
	({
		kind: "event",
		connectionId: "connection-a",
		generation: 1,
		sequence,
		sessionId: "bot-session",
		turnId: "turn-a",
		event,
	}) as AcpStreamFrame;
afterEach(cleanup);

// Catches: a submitted correction disappears before native insertion, then appears twice on acceptance.
it("keeps one waiting bot message until the same submission is accepted", async () => {
	let release!: () => void;
	let key = "";
	let accepted = false;
	registerTauriCommand("list_bots", () => [{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} }]);
	registerTauriCommand("bot_history", () => ({
		sections: [
			{
				key: "bot-session",
				anchor: null,
				sessionId: "bot-session",
				createdMs: 0,
				divider: null,
				items: [
					frame(1, { kind: "turnStarted" }),
					...(accepted
						? [
								frame(2, {
									kind: "sessionUpdate",
									update: {
										sessionUpdate: "user_message",
										messageId: "message-a",
										content: [{ type: "text", text: "Status please" }],
									},
								}),
								frame(3, { kind: "promptAccepted", messageId: "message-a", idempotencyKey: key }),
							]
						: []),
				].map((frame) => ({ kind: "event", frame })),
			},
		],
		nextSeq: accepted ? 4 : 2,
		from: 1,
		earlier: null,
	}));
	registerTauriCommand("bot_submit", (args) => {
		key = String(args?.idempotencyKey ?? "");
		return new Promise<string>((resolve) => {
			release = () => {
				accepted = true;
				resolve("turn-b");
			};
		});
	});
	registerTauriCommand("acp_connection_snapshot", () => ({
		connectionId: "connection-a",
		attachments: [{ sessionId: "bot-session", state: "prompting", activeTurn: { turnId: "turn-a", state: "running" } }],
	}));
	registerVoidTauriCommands("bot_mark_read");
	const { container } = render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	await screen.findByRole("button", { name: "Steer" });
	const editable = container.querySelector(".cm-content")!;
	await waitFor(() => expect(EditorView.findFromDOM(editable as HTMLElement)).toBeTruthy());
	EditorView.findFromDOM(editable as HTMLElement)!.dispatch({ changes: { from: 0, insert: "Status please" } });
	fireEvent.click(screen.getByRole("button", { name: /^(Send|Steer)$/ }));
	await screen.findByText("Status please");
	expect(screen.getByText("Queued")).toBeTruthy();
	expect(screen.getByRole("button", { name: "Steer" })).toBeTruthy();
	release();
	await waitFor(() => {
		expect(screen.queryByText("Queued")).toBeNull();
		expect(screen.getAllByText("Status please")).toHaveLength(1);
	});
});

// Catches: a bot paused after the last refresh loses the refused message and its reason.
it("keeps a refused message visible when admission changes after refresh", async () => {
	registerTauriCommand("list_bots", () => [{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} }]);
	registerTauriCommand("bot_history", () => ({ sections: [], nextSeq: 1, from: 1, earlier: null }));
	registerTauriCommand("bot_submit", () => Promise.reject(new Error("Bot triggers are paused")));
	registerVoidTauriCommands("bot_mark_read");
	const { container } = render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	const button = await screen.findByRole("button", { name: "Send" });
	const editable = container.querySelector(".cm-content") as HTMLElement;
	await waitFor(() => expect(EditorView.findFromDOM(editable)).toBeTruthy());
	EditorView.findFromDOM(editable)!.dispatch({ changes: { from: 0, insert: "Keep this request" } });
	await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
	fireEvent.click(button);
	await screen.findByText("Send failed. Bot triggers are paused Check the conversation before retrying.");
	expect(screen.getAllByText("Keep this request")).toHaveLength(1);
	expect(screen.getByRole("button", { name: "Retry sending Keep this request" })).toBeTruthy();
});
