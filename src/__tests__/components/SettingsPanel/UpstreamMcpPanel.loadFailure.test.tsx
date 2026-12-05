import { render } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { logError } = vi.hoisted(() => ({ logError: vi.fn() }));
vi.mock("../../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), error: logError, info: vi.fn(), warn: vi.fn() },
}));
vi.mock("../../../transport", () => ({ rpc: vi.fn() }));

import { UpstreamMcpPanel } from "../../../components/SettingsPanel/tabs/services/UpstreamMcpPanel";
import { rpc } from "../../../transport";

beforeEach(() => {
	vi.useFakeTimers();
	vi.mocked(rpc).mockImplementation((command: string) => {
		if (command === "load_mcp_upstreams") return Promise.reject(new Error("config unreadable"));
		if (command === "get_mcp_upstream_status") return Promise.resolve({ upstreams: [] });
		return Promise.resolve(undefined);
	});
});
afterEach(() => {
	vi.clearAllTimers();
	vi.useRealTimers();
	vi.clearAllMocks();
});

// Catches: a failed load renders "No upstream servers configured." and logs nothing, so the user
// believes the list is empty and may re-add servers over a config that failed to read (review #97).
it("reports a failed upstream load instead of claiming none are configured", async () => {
	const view = render(() => <UpstreamMcpPanel />);
	await vi.advanceTimersByTimeAsync(0);

	expect(view.queryByText("No upstream servers configured.")).toBeNull();
	expect(view.getByRole("alert").textContent).toContain("config unreadable");
	expect(logError).toHaveBeenCalled();
	view.unmount();
});
