import { fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("../../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), error: vi.fn(), info: vi.fn(), warn: vi.fn() },
}));
vi.mock("../../../transport", () => ({ rpc: vi.fn() }));
vi.mock("../../../components/SettingsPanel/MachineSelector", () => ({
	MachineSelector: (p: { onChange: (id: string | undefined) => void }) => (
		<button type="button" onClick={() => p.onChange("vps")}>
			switch-machine
		</button>
	),
}));

import { UpstreamMcpPanel } from "../../../components/SettingsPanel/tabs/services/UpstreamMcpPanel";
import { rpc } from "../../../transport";

const server = (name: string) => ({
	id: name,
	name,
	transport: { type: "http", url: `https://${name}.test/mcp` },
	enabled: true,
});

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
	vi.clearAllTimers();
	vi.useRealTimers();
	vi.clearAllMocks();
});

it("catches a slow upstream list from the previous machine landing on the newly selected one", async () => {
	let releaseLocal: (v: unknown) => void = () => {};
	vi.mocked(rpc).mockImplementation((command: string, _args: unknown, machine?: string | null) => {
		if (command === "load_mcp_upstreams")
			return machine === undefined
				? new Promise((r) => (releaseLocal = r))
				: Promise.resolve({ servers: [server("vps-server")] });
		if (command === "get_mcp_upstream_status") return Promise.resolve({ upstreams: [] });
		return Promise.resolve(undefined);
	});
	const view = render(() => <UpstreamMcpPanel />);
	fireEvent.click(view.getByText("switch-machine"));
	await vi.advanceTimersByTimeAsync(0);
	expect(view.queryByText("vps-server")).not.toBeNull();
	releaseLocal({ servers: [server("local-server")] });
	await vi.advanceTimersByTimeAsync(0);
	expect(view.queryByText("local-server")).toBeNull();
	expect(view.queryByText("vps-server")).not.toBeNull();
	view.unmount();
});
