import { createRoot } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { useAgentDetection } from "../../hooks/useAgentDetection";
import { useTerminalContextMenus } from "../../hooks/useTerminalContextMenus";
import { agentConfigsStore, invalidateAgentConfigs } from "../../stores/agentConfigs";
import { setRemoteBaseUrlLookup, setRepoConnectionLookup } from "../../transportRuntime";
import { mockInvoke } from "../mocks/tauri";

const host = "http://build.example:9876";
const connectionId = "build-host";

afterEach(() => {
	invalidateAgentConfigs(connectionId);
	setRemoteBaseUrlLookup(() => undefined);
	setRepoConnectionLookup(() => undefined);
	mockInvoke.mockReset().mockResolvedValue(undefined);
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
});

it("lists remote profiles and omits missing agents, never desktop profiles after a failed remote probe", async () => {
	setRepoConnectionLookup((path) => (path === "/remote/repo" ? connectionId : undefined));
	setRemoteBaseUrlLookup((id) => (id === connectionId ? host : undefined));
	mockInvoke.mockResolvedValue({ claude: { path: "/opt/homebrew/bin/claude", version: null } });
	vi.spyOn(agentConfigsStore, "getRunConfigs").mockReturnValue([
		{ name: "Desktop only", command: "desktop-agent", args: [], env: {}, is_default: true },
	]);
	let reachable = true;
	let pendingProbe: Promise<Response> | undefined;
	const fetchRemote = vi.fn(async (input: string) => {
		if (input === `${host}/config/agents`) {
			return Response.json({
				agents: {
					codex: {
						run_configs: [
							{ name: "Server default", command: "codex", args: [], is_default: true },
							{ name: "Review", command: "codex", args: ["review"], is_default: false },
						],
					},
				},
			});
		}
		if (input === `${host}/agents/detect-all`) {
			if (!reachable) return new Response("Unavailable", { status: 503 });
			if (pendingProbe) return pendingProbe;
			return Response.json({ codex: { path: "/usr/bin/codex", version: null } });
		}
		throw new Error(`Unexpected HTTP request: ${input}`);
	});
	vi.stubGlobal("fetch", fetchRemote);

	await createRoot(async (dispose) => {
		try {
			const agentDetection = useAgentDetection();
			const launch = vi.fn();
			const menus = useTerminalContextMenus({
				contextMenuVisible: () => false,
				agentDetection,
				gitOps: { handleAddTerminalToWorkspace: launch },
			} as unknown as Parameters<typeof useTerminalContextMenus>[0]);
			await agentDetection.detectAll();
			const labels = async (path: string) =>
				(await menus.buildNewTabAgentMenuItems(path, "main")).map((item) => item.label);

			const stale = await menus.buildNewTabAgentMenuItems("/remote/repo", "main");
			expect(stale.map((item) => item.label)).toEqual(["Codex CLI Server default", "Codex CLI Review"]);
			expect(stale.find((item) => item.agentType === "claude")).toBeUndefined();
			expect(stale.some((item) => item.configName === "Desktop only")).toBe(false);
			const staleLaunch = stale.find((item) => item.agentType === "codex" && item.configName === "Review")!;
			const delayed = Promise.withResolvers<Response>();
			pendingProbe = delayed.promise;
			const pending = labels("/remote/repo");
			invalidateAgentConfigs(connectionId); // Connection lifecycle drops its store even if the URL stays the same.
			delayed.resolve(Response.json({ codex: { path: "/usr/bin/codex", version: null } }));
			expect(await pending).toEqual([]);
			await staleLaunch.action();
			expect(launch).not.toHaveBeenCalled();
			pendingProbe = undefined;
			reachable = false;
			expect(await labels("/remote/repo")).toEqual([]);
			const local = await menus.buildNewTabAgentMenuItems("/local/repo", "main");
			expect(local.filter((item) => !item.disabled).map((item) => item.label)).toEqual(["Claude Code"]);
			expect(local.find((item) => item.agentType === "codex")).toBeUndefined();
		} finally {
			dispose();
		}
	});
});
