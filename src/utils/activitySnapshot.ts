import { globalWorkspaceStore } from "../stores/globalWorkspace";
import { repositoriesStore } from "../stores/repositories";
import { terminalsStore } from "../stores/terminals";
import { getSessionConnection } from "../transportRuntime";
import { displayTask } from "./displayTask";
import { isWorkingActivity, type SessionActivity } from "./terminalVisualState";

/** Extract project name (last path segment) from cwd */
export function projectName(cwd: string | null): string | null {
	if (!cwd) return null;
	const segments = cwd.replace(/\/+$/, "").split("/");
	return segments.at(-1)! || null;
}

/** Use the same repository display name as tabs and the owning workspace's branch. */
export function terminalProjectName(id: string, cwd: string | null): string | null {
	const repoName = repositoriesStore.getRepoForTerminal(id);
	if (!repoName) return projectName(cwd);
	const owner = repositoriesStore.findOwnerForTerminal(id);
	const workspace = owner ? repositoriesStore.get(owner.repoPath)?.workspaces[owner.workspaceId] : undefined;
	return workspace?.kind === "worktree" ? `${repoName} · ${workspace.branchName}` : repoName;
}

/** Map the backend activity value to the dashboard badge. */
export function terminalStatusLabel(
	activity: SessionActivity | null | undefined,
	classNames: { error: string; waiting: string; working: string; background: string; idle: string },
): { label: string; className: string } {
	if (activity === "error") return { label: "Error", className: classNames.error };
	if (activity === "question") return { label: "Waiting for input", className: classNames.waiting };
	if (activity === "stalled") return { label: "Stalled", className: classNames.waiting };
	if (activity === "background") return { label: "Background", className: classNames.background };
	if (activity === "busy") return { label: "Working", className: classNames.working };
	if (activity === "completed") return { label: "Completed", className: classNames.idle };
	if (activity === "idle") return { label: "Idle", className: classNames.idle };
	return { label: "—", className: classNames.idle };
}

/** Reconcile a persistent display spine with the current terminal set, then return
 *  ids partitioned working-first / idle-second, each group in spine (first-seen) order.
 *
 *  Mutates `spine` in place: drops removed terminals (preserving order), appends
 *  newly-seen ones at the end. A terminal's rendered position is a pure function of
 *  (working, spine-index) — so a row moves ONLY when it crosses the working/idle
 *  boundary (a real state change), never on a recency/timestamp tick. This is what
 *  keeps the dashboard from reshuffling avanti-e-indietro on every poll. */
export function reconcileActivityOrder(spine: string[], ids: string[], isWorking: (id: string) => boolean): string[] {
	const present = new Set(ids);
	for (let i = spine.length - 1; i >= 0; i--) {
		if (!present.has(spine[i])) spine.splice(i, 1);
	}
	for (const id of ids) if (!spine.includes(id)) spine.push(id);
	const working: string[] = [];
	const idle: string[] = [];
	for (const id of spine) (isWorking(id) ? working : idle).push(id);
	return [...working, ...idle];
}

export interface ActivityTerminalRow {
	project: string | null;
	id: string;
	name: string;
	activity: SessionActivity;
	sessionId: string | null;
	connectionId?: string | null;
	agentType: string | null;
	agentIntent: string | null;
	currentTask: string | null;
	lastPrompt: string | null;
	activeSubTasks: number;
	cwd: string | null;
	lastDataAt: number | null;
	idleSince: number | null;
	isActive: boolean;
	isPromoted: boolean;
	subAgentTag: string | null;
	lastError?: string | null;
	canContinue?: boolean;
	isBackground?: boolean;
}

export interface ActivitySnapshot {
	terminals: ActivityTerminalRow[];
}

// Persistent display spine for the detached/serialized snapshot. Module-level so
// it survives across the 1s serialize ticks — keeps rows from reshuffling while
// their working/idle state is unchanged. The inline overlay keeps its own spine.
const snapshotSpine: string[] = [];

export function buildActivitySnapshot(): ActivitySnapshot {
	const ids = terminalsStore.getAttachedIds();
	const rowById = new Map<string, ActivityTerminalRow>();
	for (const id of ids) {
		const t = terminalsStore.get(id);
		rowById.set(id, {
			id,
			name: t?.name ?? "",
			project: terminalProjectName(id, t?.cwd ?? null),
			activity: t?.sessionActivity ?? "unknown",
			sessionId: t?.sessionId ?? null,
			connectionId: t?.sessionId ? (getSessionConnection(t.sessionId) ?? null) : null,
			agentType: t?.agentType ?? null,
			agentIntent: t?.agentIntent ?? null,
			currentTask: displayTask(t?.currentTask, t?.agentType),
			lastPrompt: t?.lastPrompt ?? null,
			activeSubTasks: t?.activeSubTasks ?? 0,
			cwd: t?.cwd ?? null,
			lastDataAt: terminalsStore.getLastDataAt(id),
			idleSince: t?.idleSince ?? null,
			isActive: terminalsStore.state.activeId === id,
			isPromoted: globalWorkspaceStore.isPromoted(id),
			subAgentTag: terminalsStore.getSubAgentTag(id),
			lastError: t?.lastError,
			canContinue: Boolean(t?.sessionId && !t.suspended && t.shellState !== "exited"),
			isBackground: t?.sessionActivity === "background",
		});
	}
	const isWorking = (id: string): boolean => {
		const r = rowById.get(id);
		return isWorkingActivity(r?.activity);
	};
	const order = reconcileActivityOrder(snapshotSpine, ids, isWorking);
	return { terminals: order.map((id) => rowById.get(id)).filter((r): r is ActivityTerminalRow => !!r) };
}
