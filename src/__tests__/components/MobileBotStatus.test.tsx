// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { BotWorkspace } from "../../components/Bots/BotWorkspace";
import { BotsGroup } from "../../mobile/components/BotsGroup";
import { waitingItemsStore } from "../../stores/waitingItems";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

const bot = {
	id: "bot-a",
	name: "Ops",
	botType: "orchestrator",
	triggersPaused: false,
	runConfig: {},
	previousBindings: [],
};
let status: string;
let stopReason: string | null;

const frame = (sequence: number, event: unknown) => ({
	kind: "event",
	frame: {
		kind: "event",
		connectionId: "connection-a",
		generation: 1,
		sequence,
		sessionId: "bot-session",
		turnId: "turn-a",
		event,
	},
});

beforeEach(() => {
	status = "working";
	stopReason = null;
	registerTauriCommand("list_bots", () => [bot]);
	registerTauriCommand("bot_workspace", () => ({
		bot,
		status,
		crew: [],
		pendingHands: [],
		gates: [],
		workflowRuns: [],
		triggerHealth: "Enabled",
		context: "Not reported",
		contextPercent: null,
	}));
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
					...(stopReason ? [frame(2, { kind: "turnSettled", stopReason, usage: null })] : []),
				],
			},
		],
		nextSeq: stopReason ? 3 : 2,
		from: 1,
		earlier: null,
	}));
	registerTauriCommand("boss_attention", () => ({
		bots: [{ id: "bot-a", name: "Ops", shortcutIndex: 1, status, detail: null, needsYou: 0, children: [] }],
		items: [],
		health: [],
		warnings: [],
		fabbrica: { state: "absent", console: null },
	}));
	registerVoidTauriCommands("bot_mark_read");
});
afterEach(() => {
	cleanup();
	waitingItemsStore._resetForTest();
	vi.clearAllMocks();
});

/** The backend publishes this event after every change of a bot's activity. */
function publishStatus(next: string): void {
	status = next;
	for (const [name, handler] of vi.mocked(listen).mock.calls) {
		if (name === "boss-attention-changed") handler({ event: name, id: 1, payload: {} });
	}
}

// Catches: the open conversation keeps the working dot after the turn ended, because the
// header reads its own copy of the status on a timer. waitFor gives up before that timer ticks.
it.each(["cancelled", "end_turn"])("shows the end of a turn in the open phone header: %s", async (reason) => {
	render(() => <BotWorkspace botId="bot-a" onMobileBack={() => {}} />);
	expect(await screen.findByRole("img", { name: "working" })).toHaveAttribute("data-state", "working");
	stopReason = reason;
	publishStatus("idle");
	await waitFor(() => expect(screen.getByRole("img", { name: "idle" })).toHaveAttribute("data-state", "idle"));
	expect(screen.queryByRole("img", { name: "working" })).toBeNull();
});

// Catches: the phone list keeps the old status until it is opened again.
it("shows the end of a turn in the open phone list", async () => {
	render(() => <BotsGroup />);
	expect(await screen.findByText("working")).toBeInTheDocument();
	publishStatus("idle");
	expect(await screen.findByText("idle")).toBeInTheDocument();
	expect(screen.queryByText("working")).toBeNull();
});

// Catches: a read that fails while the app restarts leaves "Set up a bot" on the phone, and
// no event follows to read the bots again.
it("shows no setup entry while the bots are not known and loads them again after a failed read", async () => {
	const answer = vi.fn().mockRejectedValue(new Error("502"));
	registerTauriCommand("boss_attention", answer);
	render(() => <BotsGroup />);
	await waitFor(() => expect(waitingItemsStore.failed()).toBe(true));
	expect(screen.queryByText("Set up a bot")).toBeNull();
	answer.mockResolvedValue({
		bots: [{ id: "bot-a", name: "Ops", shortcutIndex: 1, status, detail: null, needsYou: 0, children: [] }],
		items: [],
		health: [],
		warnings: [],
		fabbrica: { state: "absent", console: null },
	});
	expect(await screen.findByText("Ops", undefined, { timeout: 3000 })).toBeInTheDocument();
	expect(waitingItemsStore.failed()).toBe(false);
});
