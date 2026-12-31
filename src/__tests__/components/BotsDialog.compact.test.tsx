// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { BotsDialog } from "../../components/Bots/BotsDialog";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

afterEach(cleanup);

// Catches: a compact control that a program without compaction shows, or that works with one program only,
// and a refused compaction that looks like a success.
it.each([
	["its extension", 1, [], "idle", "enabled"],
	["its announced command", null, ["review", "compact"], "idle", "enabled"],
	["its announced command, in a turn", null, ["compact"], "prompting", "disabled"],
	["nothing", null, ["review"], "idle", "absent"],
])("compacts the session of a bot whose program has %s", async (_, egoCompactVersion, commands, state, expected) => {
	const sent: unknown[] = [];
	const frame = {
		kind: "event",
		connectionId: "connection-a",
		generation: 1,
		sequence: 1,
		sessionId: "session-a",
		turnId: "turn-a",
		event: { kind: "turnStarted" },
	};
	const section = { key: "a", sessionId: "session-a", items: [{ kind: "event", seq: 1, frame }] };
	registerTauriCommand("list_bots", () => [{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} }]);
	registerTauriCommand("bot_history", () => ({ sections: [section], nextSeq: 2, from: 1, earlier: null }));
	registerTauriCommand("acp_connection_snapshot", () => ({
		connectionId: "connection-a",
		capabilities: { egoCompactVersion },
		attachments: [
			{
				sessionId: "session-a",
				state,
				activeTurn: null,
				availableCommands: commands.map((name) => ({ name, description: name })),
				usage: { context: { used: 124_000, size: 200_000 }, endTurn: null },
			},
		],
	}));
	registerTauriCommand("acp_session_compact", (args) => {
		sent.push(args);
		return egoCompactVersion
			? { route: "extension", publication: { kind: "not_published", diagnostic: "the disk is full" } }
			: { route: "command", sessionId: "session-a", turnId: "turn-b" };
	});
	registerVoidTauriCommands("bot_mark_read");
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	expect((await screen.findByLabelText("Context usage")).textContent).toBe("38% free");
	const button = screen.queryByRole("button", { name: "Compact context", hidden: true }) as HTMLButtonElement | null;
	expect(button ? (button.disabled ? "disabled" : "enabled") : "absent").toBe(expected);
	expect(screen.queryByRole("button", { name: "Fresh start", hidden: true })).toBeNull();
	if (expected !== "enabled") return;
	fireEvent.click(button!);
	await waitFor(() =>
		expect(sent).toEqual([
			{ connectionId: "connection-a", sessionId: "session-a", requestId: expect.stringMatching(/^[0-9a-f-]{36}$/) },
		]),
	);
	if (egoCompactVersion) await screen.findByText("Compaction was not published: the disk is full");
});
