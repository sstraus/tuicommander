import { afterEach, describe, expect, it } from "vitest";
import { applySessionStateEvent } from "../../hooks/useAgentPolling";
import type { SessionInfo } from "../../mobile/useSessions";
import { deriveStatus } from "../../mobile/utils/deriveStatus";
import { snapshotToRows } from "../../panelAdapters/activity";
import { terminalsStore } from "../../stores/terminals";
import { buildActivitySnapshot } from "../../utils/activitySnapshot";
import { terminalActivityOf } from "../../utils/terminalActivityOf";

/** One backend snapshot as every transport carries it (Rust SessionState). */
const idleAgentWithBusyShell = {
	agent_type: "claude",
	agent_state: "idle",
	shell_state: "busy",
	activity: "idle" as const,
	awaiting_input: false,
	rate_limited: false,
	last_activity_ms: 1,
};

describe("the backend activity value on every screen (#3281-3a0d)", () => {
	const ids: string[] = [];
	afterEach(() => {
		for (const id of ids.splice(0)) terminalsStore.remove(id);
	});

	// Catches: a UI layer that recombines shell-busy with agent state and
	// disagrees with another screen (sidebar idle, dashboard working, mobile busy).
	it("shows an idle agent with busy shell output as idle in the sidebar, dashboard and mobile", () => {
		const id = terminalsStore.add({
			sessionId: "activity-s1",
			fontSize: 14,
			name: "t",
			cwd: "/repo",
			awaitingInput: null,
			agentType: "claude",
		});
		ids.push(id);
		applySessionStateEvent({ session_id: "activity-s1", state: idleAgentWithBusyShell });

		const sidebar = terminalActivityOf(id);
		const row = snapshotToRows(buildActivitySnapshot()).find((r) => r.id === id);
		const mobile = deriveStatus({
			session_id: "activity-s1",
			cwd: "/repo",
			worktree_path: null,
			worktree_branch: null,
			state: idleAgentWithBusyShell,
		} satisfies SessionInfo);

		expect({ sidebar, dashboard: row?.status.label, dashboardWorking: row?.isWorking, mobile }).toEqual({
			sidebar: "idle",
			dashboard: "Idle",
			dashboardWorking: false,
			mobile: "idle",
		});
	});
});
