import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("../../../invoke", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { TelegramTab } from "../../../components/SettingsPanel/tabs/TelegramTab";

const SETTINGS = {
	enabled: true,
	token_set: true,
	bot_alias: "",
	registered_agent_name: null,
	chats: [],
	pairing_pending: false,
	recent_events: [],
	connected: true,
	polling_owner: "this_app",
	last_error: null,
	last_message_time: null,
};

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
	cleanup();
	invoke.mockReset();
	vi.useRealTimers();
});

// Catches: "Telegram settings unavailable" stays on screen after the next poll succeeds, so the page
// contradicts its own fresh status (review #97).
it("clears a settings-unavailable error once a later poll succeeds", async () => {
	invoke.mockRejectedValueOnce("offline").mockResolvedValue(SETTINGS);
	render(() => <TelegramTab />);
	await vi.advanceTimersByTimeAsync(0);
	expect(screen.getByRole("alert").textContent).toContain("Telegram settings unavailable");

	await vi.advanceTimersByTimeAsync(3000);

	expect(screen.queryByRole("alert")).toBeNull();
});
