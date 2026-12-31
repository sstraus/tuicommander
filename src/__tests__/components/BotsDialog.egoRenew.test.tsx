// @vitest-environment jsdom
import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it } from "vitest";
import { BotsDialog } from "../../components/Bots/BotsDialog";
import { acpTranscript } from "../../stores/acpTranscript";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

const providerFailure = {
	kind: "event",
	connectionId: "connection-a",
	generation: 1,
	sequence: 1,
	sessionId: "bot-session",
	turnId: "turn-a",
	event: {
		kind: "turnFailed",
		message: "provider request failed",
		state: "idle",
		code: 1020,
		data: { kind: "provider" },
	},
};

const account = (name: string, number: number) => ({
	name,
	credential: { state: "stored", detail: "" },
	models: [],
	accounts: [{ number, state: "expired" }],
});

function serve(model: string | undefined) {
	registerTauriCommand("list_bots", () => [
		{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: model ? { model } : {} },
	]);
	registerTauriCommand("bot_history", () => ({
		sections: [
			{
				key: "bot-session",
				anchor: null,
				sessionId: "bot-session",
				createdMs: 0,
				divider: null,
				items: [{ kind: "event", frame: providerFailure }],
			},
		],
		nextSeq: 2,
	}));
	registerTauriCommand("ego_providers", () => ({
		defaultModel: null,
		providers: [account("anthropic", 2), account("openai-codex", 1)],
	}));
	registerTauriCommand("acp_connection_snapshot", () => ({ connectionId: "connection-a", attachments: [] }));
	registerVoidTauriCommands("bot_mark_read");
}

beforeEach(() => acpTranscript.reset());
afterEach(cleanup);

// Catches: the bot history transcript never learns the bot's provider, so a bot
// session that fails on an expired account offers no Renew at all.
it("offers Renew for the expired account of the bot's own provider only", async () => {
	serve("anthropic/claude-sonnet-5");
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	expect(await screen.findByRole("button", { name: "Renew anthropic account 2" })).toBeTruthy();
	expect(screen.queryByRole("button", { name: /openai-codex/ })).toBeNull();
});

it("offers no Renew when the bot has no model selected", async () => {
	serve(undefined);
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	expect(await screen.findByText(/provider request failed/)).toBeTruthy();
	expect(screen.queryByRole("button", { name: /^Renew / })).toBeNull();
});
