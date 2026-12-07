import { createRoot } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { useAgentDetection } from "../../hooks/useAgentDetection";
import { useTerminalContextMenus } from "../../hooks/useTerminalContextMenus";
import { invalidateAgentConfigs } from "../../stores/agentConfigs";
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
});

it("lists remote-only agents with remote profiles, never desktop agents after a failed remote probe", async () => {
	setRepoConnectionLookup((path) => (path === "/remote/repo" ? connectionId : undefined));
	setRemoteBaseUrlLookup((id) => (id === connectionId ? host : undefined));
	mockInvoke.mockResolvedValue({ claude: { path: "/opt/homebrew/bin/claude", version: null } });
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
				agentDetection,
				gitOps: { handleAddTerminalToWorkspace: launch },
			} as unknown as Parameters<typeof useTerminalContextMenus>[0]);
			await agentDetection.detectAll();
			const labels = async (path: string) =>
				(await menus.buildNewTabAgentMenuItems(path, "main")).map((item) => item.label);

			expect(await labels("/remote/repo")).toEqual(["Codex CLI Server default", "Codex CLI Review"]);
			const stale = await menus.buildNewTabAgentMenuItems("/remote/repo", "main");
			const delayed = Promise.withResolvers<Response>();
			pendingProbe = delayed.promise;
			const pending = labels("/remote/repo");
			invalidateAgentConfigs(connectionId); // Connection lifecycle drops its store even if the URL stays the same.
			delayed.resolve(Response.json({ codex: { path: "/usr/bin/codex", version: null } }));
			expect(await pending).toEqual([]);
			await stale[0].action();
			expect(launch).not.toHaveBeenCalled();
			pendingProbe = undefined;
			reachable = false;
			expect(await labels("/remote/repo")).toEqual([]);
			expect(await labels("/local/repo")).toEqual(["Claude Code"]);
		} finally {
			dispose();
		}
	});
});
