// @vitest-environment jsdom
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { BotsDialog } from "../../components/Bots/BotsDialog";
import { ToastContainer } from "../../components/ToastContainer/ToastContainer";
import { toastsStore } from "../../stores/toasts";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

afterEach(() => {
	cleanup();
	for (const toast of [...toastsStore.toasts]) toastsStore.remove(toast.id);
});

// Catches: messages queued in a fork that vanish without a word when the fork ends, or that are
// reported a second time when the view closes.
it.each([
	["the user closes it", true],
	["the program of the bot stops", false],
])("reports each message queued in a fork once when %s", async (reason, byUser) => {
	let open = true;
	const page = () => ({
		connectionId: "connection-a",
		sessionId: "fork-session",
		createdMs: 0,
		frames: [
			{
				kind: "event",
				connectionId: "connection-a",
				generation: 1,
				sequence: 1,
				sessionId: "fork-session",
				turnId: "turn-a",
				event: { kind: "turnStarted" },
			},
		],
		next: 1,
	});
	registerTauriCommand("list_bots", () => [{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} }]);
	registerTauriCommand("bot_history", () => ({ sections: [], nextSeq: 1, from: 1, earlier: null }));
	registerTauriCommand("bot_fork", page);
	registerTauriCommand("bot_fork_history", (args) =>
		open ? { ...page(), frames: args?.from ? [] : page().frames } : null,
	);
	registerTauriCommand("bot_fork_close", () => {
		open = false;
	});
	registerTauriCommand("acp_connection_snapshot", () => ({
		connectionId: "connection-a",
		attachments: [
			{ sessionId: "fork-session", state: "prompting", activeTurn: { turnId: "turn-a", state: "running" } },
		],
	}));
	registerVoidTauriCommands("bot_mark_read");
	render(() => <ToastContainer />);
	const dialog = render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	await screen.findByRole("tab", { name: "Fork" });
	fireEvent.click(screen.getByRole("tab", { name: "Fork" }));
	const editable = dialog.container.querySelector(".cm-content") as HTMLElement;
	await waitFor(() => expect(EditorView.findFromDOM(editable)).toBeTruthy());
	const messages = [`First, ${reason}`, `Second, ${reason}`];
	for (const text of messages) {
		EditorView.findFromDOM(editable)!.dispatch({ changes: { from: 0, insert: text } });
		const queue = await screen.findByRole("button", { name: "Queue" });
		await waitFor(() => expect(queue.hasAttribute("disabled")).toBe(false));
		fireEvent.click(queue);
		await screen.findByText(text);
	}
	expect(screen.queryByText("Queued bot message not delivered")).toBeNull();

	if (byUser) fireEvent.click(screen.getByRole("button", { name: "Close fork" }));
	else open = false;
	const reported = () => {
		expect(screen.queryByRole("tab", { name: "Fork" })).toBeNull();
		expect(screen.getAllByText("Queued bot message not delivered")).toHaveLength(2);
		for (const text of messages) expect(screen.getAllByText(text)).toHaveLength(1);
	};
	await waitFor(reported, { timeout: 4000 });
	dialog.unmount();
	await new Promise((done) => setTimeout(done, 50));
	reported();
});
