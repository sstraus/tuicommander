// @vitest-environment jsdom

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { recordedConfig } from "../../__tests__/fixtures/recordedConfig";
import { subscribeEvents } from "../../transport";
import MobileApp from "../MobileApp";

const { rpc } = vi.hoisted(() => ({ rpc: vi.fn() }));
vi.mock("../../transport", () => ({
	isTauri: () => false,
	rpc,
	subscribeEvents: vi.fn(async () => () => {}),
}));
vi.mock("../../invoke", () => ({ invoke: vi.fn(async () => ({})) }));
vi.mock("../../stores/ideas", () => ({ ideasStore: { hydrate: vi.fn() } }));
vi.mock("../mobileTheme", () => ({ loadMobileTheme: vi.fn(async () => "commander") }));
vi.mock("../useMobileNotifications", () => ({ useMobileNotifications: vi.fn() }));
vi.mock("../useVersionCheck", () => ({
	useVersionCheck: () => ({ updateAvailable: () => false, applyUpdate: vi.fn() }),
}));
vi.mock("../../components/McpConfirmHost/McpConfirmHost", () => ({ McpConfirmHost: () => <div /> }));
vi.mock("../screens/MobileChatScreen", () => ({ MobileChatScreen: () => <div>Chat conversation</div> }));
vi.mock("../../stores/appLogger", () => ({ appLogger: { warn: vi.fn(), error: vi.fn(), debug: vi.fn() } }));
beforeEach(() => {
	rpc.mockReset();
	vi.mocked(subscribeEvents).mockClear();
	history.replaceState(null, "", "/mobile");
});
afterEach(async () => {
	cleanup();
	await vi.dynamicImportSettled();
	history.replaceState(null, "", "/mobile");
});

// Catches: fresh profiles hide the only path to the setup checklist.
it("opens AI Chat before ego is configured and with experimental features off", async () => {
	rpc.mockImplementation(async (command: string) =>
		command === "load_config" ? recordedConfig({ ego_executable: "", experimental_features_enabled: false }) : [],
	);
	const view = render(() => <MobileApp />);
	await waitFor(() => expect(view.getByRole("button", { name: /^Chat$/ })).toBeTruthy());
	fireEvent.click(view.getByRole("button", { name: /^Chat$/ }));
	await waitFor(() => expect(view.getByText("Chat conversation")).toBeTruthy());
});

// Catches: a slow config read strands a linked conversation outside Chat.
it("opens a linked Chat without waiting for configuration", async () => {
	rpc.mockImplementation((command: string) =>
		command === "load_config" ? new Promise(() => {}) : Promise.resolve([]),
	);
	history.replaceState(null, "", "/mobile?session=saved-chat&request=exact-request");
	const view = render(() => <MobileApp />);
	await waitFor(() => expect(view.getByText("Chat conversation")).toBeTruthy());
	expect(view.getByRole("button", { name: /^Chat$/ })).toHaveAttribute("aria-current", "page");
});
