// @vitest-environment jsdom

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import type { SubscribePtyOptions } from "../../transport";
import MobileApp from "../MobileApp";
import type { SessionInfo } from "../useSessions";

const session = {
	session_id: "busy-owner",
	cwd: null,
	worktree_path: null,
	worktree_branch: null,
	state: { awaiting_input: false, rate_limited: false, last_activity_ms: 1, queued_commands: 1, shell_state: "busy" },
} satisfies SessionInfo;
const [hostError, setHostError] = createSignal<string | null>(null);
let pty: SubscribePtyOptions | undefined;

vi.mock("../../transport", async (original) => ({
	...(await original<typeof import("../../transport")>()),
	rpc: vi.fn(async (command: string) => {
		if (command === "list_queued_agent_commands") {
			return [{ id: 42, text: "owner B", kind: "user_command", send_now: "interrupt" }];
		}
		return null;
	}),
	subscribeEvents: vi.fn(async () => () => {}),
	subscribePty: vi.fn(async (_id: string, _onData: unknown, _onExit: unknown, options: SubscribePtyOptions) => {
		pty = options;
		return Object.assign(() => {}, { pause() {}, resume() {} });
	}),
}));
vi.mock("../../stores/appLogger", () => ({ appLogger: { warn: vi.fn(), info: vi.fn(), error: vi.fn() } }));
vi.mock("../../stores/ideas", () => ({ ideasStore: { hydrate: vi.fn() } }));
vi.mock("../useSessions", () => ({
	useSessions: () => ({
		aiChatAvailable: () => false,
		sessions: () => [session], // The last successful poll remains visible through an error.
		loading: () => false,
		refreshing: () => false,
		error: hostError,
		authError: () => false,
		refresh: vi.fn(),
	}),
}));
vi.mock("../useMobileNotifications", () => ({ useMobileNotifications: vi.fn() }));
vi.mock("../mobileTheme", () => ({ loadMobileTheme: vi.fn(async () => "commander") }));
vi.mock("../../components/WorkflowDesigner/WorkflowApprovalHost", () => ({ WorkflowApprovalHost: () => <div /> }));
vi.mock("../useVersionCheck", () => ({
	useVersionCheck: () => ({ updateAvailable: () => false, applyUpdate: vi.fn() }),
}));
vi.mock("../../components/McpConfirmHost/McpConfirmHost", () => ({ McpConfirmHost: () => <div /> }));

beforeAll(async () => {
	await Promise.all([
		import("../screens/SessionDetailScreen"),
		import("../mobileTheme"),
		import("../../components/WorkflowDesigner/WorkflowApprovalHost"),
	]);
}, 60_000);

afterEach(async () => {
	cleanup();
	await vi.dynamicImportSettled();
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
	setHostError(null);
	pty = undefined;
	history.replaceState(null, "", "/mobile");
});

// Catches a stale actionable row during a host poll error or the PTY reconnect banner's grace period.
it("gates steering on both host health and immediate PTY readiness while keeping the stale row", async () => {
	history.replaceState(null, "", "/mobile/session/busy-owner");
	vi.stubGlobal(
		"fetch",
		vi.fn(async () => Response.json({ lines: [], nextOffset: 0 })),
	);
	const view = render(() => <MobileApp />);
	const steer = () => view.queryByRole("button", { name: "Steer queued prompt owner B" });
	const cancel = () => view.getByRole("button", { name: "Cancel queued prompt owner B" });
	await waitFor(() => expect(pty).toBeDefined());
	await waitFor(() => expect(steer()).not.toBeNull());

	setHostError("Could not connect to the server.");
	expect(view.getByRole("heading", { name: "Server unreachable" })).toBeDefined();
	expect(steer()).toBeNull();
	expect(cancel()).toBeDefined();
	setHostError(null);
	expect(steer()).not.toBeNull();

	pty!.onReconnecting?.(1, 10);
	expect(view.queryByRole("heading", { name: "Server unreachable" })).toBeNull();
	expect(steer()).toBeNull();
	expect(cancel()).toBeDefined();
	pty!.onReconnected?.();
	expect(steer()).not.toBeNull();

	pty!.onStateChange?.({ ...session.state, shell_state: "idle" });
	expect(steer()).not.toBeNull();
	pty!.onStateChange?.({ ...session.state, awaiting_input: true });
	expect(steer()).toBeNull();
	pty!.onStateChange?.(session.state);
	expect(steer()).not.toBeNull();

	let visibility: DocumentVisibilityState = "visible";
	vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
	visibility = "hidden";
	document.dispatchEvent(new Event("visibilitychange"));
	expect(steer()).toBeNull();
	visibility = "visible";
	document.dispatchEvent(new Event("visibilitychange"));
	expect(steer()).toBeNull();
	pty!.onStateChange?.(session.state);
	expect(steer()).not.toBeNull();
});
