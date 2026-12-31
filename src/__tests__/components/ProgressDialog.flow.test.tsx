import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

vi.mock("@tauri-apps/plugin-notification", () => ({
	isPermissionGranted: vi.fn().mockResolvedValue(true),
	requestPermission: vi.fn().mockResolvedValue("granted"),
	sendNotification: vi.fn(),
}));
vi.mock("../../stores/notifications", () => ({ notificationsStore: { isSessionSilenced: () => false } }));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: vi.fn() }, setToastBellMirrorResolver: vi.fn() }));
vi.mock("../../stores/repositories", () => ({
	repositoriesStore: { state: { activeRepoPath: "/repo" }, getPaths: () => ["/repo"], get: () => undefined },
}));
vi.mock("../../stores/terminals", () => ({
	registerBlockFoldingGate: vi.fn(),
	terminalsStore: { state: { activeId: null, terminals: {} } },
}));

const warning = "Unbound tab: exact Claude transcript not found, its subagents are not shown";
const flow = {
	project: "/repo",
	participants: [{ id: "pty:bound", kind: "terminal", title: "Bound terminal", live: true }],
	events: [],
	truncated: false,
	warnings: [warning],
};

beforeEach(() => {
	vi.clearAllMocks();
	vi.resetModules();
	registerTauriCommand("progress_flow", () => flow);
	registerTauriCommand("progress_list", () => ({ project: "/repo", entries: [], ptyIds: [], nextCursor: null }));
	registerVoidTauriCommands("progress_mark_viewed");
});
afterEach(cleanup);

async function openFlow() {
	const { progressStore } = await import("../../stores/progress");
	progressStore.open("/repo", null);
	progressStore.setView("flow");
	await vi.waitFor(() => expect(progressStore.state.flows["/repo"]?.loading).toBe(false));
	const { ProgressDialog } = await import("../../components/ProgressDialog/ProgressDialog");
	render(() => <ProgressDialog embedded />);
	return progressStore;
}

it("shows an unbound terminal reason above the bound terminal diagram", async () => {
	// Catches: a partial transcript read has no visible reason, or hides the valid lanes.
	await openFlow();
	expect(screen.getByText(warning)).toBeTruthy();
	expect(screen.getByText("Bound terminal")).toBeTruthy();
});

it("keeps the loaded diagram visible beside a later read error", async () => {
	// Catches: an error replaces data which is still available in the store.
	const store = await openFlow();
	registerTauriCommand("progress_flow", () => Promise.reject(new Error("flow read failed")));
	await store.refreshFlow("/repo");
	expect(screen.getByText("flow read failed")).toBeTruthy();
	expect(screen.getByText("Bound terminal")).toBeTruthy();
});
