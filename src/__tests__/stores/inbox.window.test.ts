import { unwrap } from "solid-js/store";
import { afterEach, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../mobile/useSessions";
import { agentsSection } from "../../stores/agentsSection";
import { inboxStore } from "../../stores/inbox";
import type { InboxEntry } from "../../stores/inboxTypes";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { waitingItemsStore } from "../../stores/waitingItems";
import { makeTerminal } from "../helpers/store";
import { mockInvoke } from "../mocks/tauri";

const releases: (() => void)[] = [];

afterEach(() => {
	repositoriesStore._testCancelPendingSave();
	for (const release of releases.splice(0)) release();
	agentsSection._testStopTracking();
	waitingItemsStore._resetForTest();
});

const PROJECT = "/repos/shop";
const WORKTREE = "/repos/shop__wt/cart";
const AT = Date.UTC(2026, 11, 28, 9, 0);

/** One Rust session as `list_active_sessions` returns it. */
function session(id: string, name: string, state: Record<string, unknown>): SessionInfo {
	return {
		session_id: id,
		cwd: WORKTREE,
		worktree_path: null,
		worktree_branch: null,
		display_name: name,
		state: { awaiting_input: false, rate_limited: false, last_activity_ms: AT, ...state },
	};
}

const SESSIONS = [
	session("s-busy", "Builder", { agent_type: "claude", activity: "busy", agent_intent: "Fix the cart" }),
	session("s-error", "Tester", { agent_type: "codex", activity: "error", last_error: "Rate limit" }),
	session("s-worker", "Worker", { agent_type: "claude", activity: "busy" }),
	session("s-idle", "Reader", { agent_type: "claude", activity: "idle" }),
	session("s-shell", "make", { activity: "busy", queued_commands: 1 }),
];

const shown = (entries: InboxEntry[]) =>
	entries
		.map(({ id, section, name, project, status, preview }) => ({ id, section, name, project, status, preview }))
		.sort((a, b) => a.id.localeCompare(b.id));

// Catches: an agent, a bot worker or a project name that differs between the docked Inbox and its window, and
// entry ids that the main window cannot find when the window asks to open one.
it("shows the same rows in its own window as docked, and opens them through the owner", async () => {
	mockInvoke.mockImplementation(async (command: string) =>
		command === "boss_attention"
			? {
					items: [],
					health: [],
					warnings: [],
					bots: [
						{
							id: "b1",
							name: "Orchestrator",
							status: "working",
							children: [{ id: "s-worker", name: "Worker", status: "working" }],
						},
					],
				}
			: undefined,
	);
	repositoriesStore.add({ path: PROJECT, displayName: "Shop" });
	repositoriesStore.setWorkspace(PROJECT, "cart", { worktreePath: WORKTREE });
	const repositories = structuredClone(unwrap(repositoriesStore.state.repositories));
	for (const row of SESSIONS) {
		const id = terminalsStore.add(makeTerminal({ name: row.display_name ?? "", sessionId: row.session_id }));
		terminalsStore.update(id, {
			repoPath: PROJECT,
			agentType: (row.state?.agent_type ?? null) as never,
			sessionActivity: row.state?.activity,
			lastError: row.state?.last_error ?? null,
			agentIntent: row.state?.agent_intent ?? null,
			queuedCommands: row.state?.queued_commands ?? 0,
			lastActivityAt: AT,
		} as never);
	}
	releases.push(inboxStore.retain());
	await vi.waitFor(() => expect(inboxStore.entries().some((entry) => entry.id === "bot:b1")).toBe(true));
	const docked = shown(inboxStore.entries());
	expect(docked.map((entry) => [entry.section, entry.name, entry.project, entry.status])).toEqual([
		["activity", "Builder", "Shop", "working"],
		["answer", "Tester", "Shop", "error"],
		["activity", "Worker", "Orchestrator", "working"],
		["activity", "Orchestrator", "Bots", "working"],
	]);

	// The window's WebView has neither tabs nor repositories.
	for (const id of [...terminalsStore.getIds()]) terminalsStore.remove(id);
	repositoriesStore.remove(PROJECT);
	const opened: string[] = [];
	releases.push(
		inboxStore.attachWindow({
			sessions: SESSIONS,
			failed: false,
			repositories,
			onOpen: (id) => opened.push(id),
		}),
	);
	expect(shown(inboxStore.entries())).toEqual(docked);
	inboxStore
		.entries()
		.find((entry) => entry.name === "Builder")
		?.open();
	expect(opened).toEqual(['agent:[null,"s-busy"]']);
});
