import type { AgentInput } from "../components/Sidebar/agentsOverview";
import type { SessionInfo } from "../mobile/useSessions";
import { agentsSection, botOfSession, folderName } from "../stores/agentsSection";
import { globalWorkspaceStore } from "../stores/globalWorkspace";
import { type RepositoryState, repositoriesStore } from "../stores/repositories";
import { terminalsStore } from "../stores/terminals";
import { displayTask } from "../utils/displayTask";
import { getRepoTextColor } from "../utils/repoColor";
import { resolveRepoOwnerIn } from "../utils/repoOwnership";

/**
 * What the Agents tab shows and only the main window knows. The sessions themselves come from Rust,
 * so the detached window stays live while the main window is hidden.
 */
export interface MainWindowFacts {
	activeSession: string | null;
	/** Main-window tab name by session ID. */
	names: Record<string, string>;
	/** Session IDs in the Global Workspace. */
	promoted: string[];
	/** Session IDs with a completion that was not viewed. */
	unseen: string[];
	/** Completion time by session ID. */
	delivered: Record<string, number>;
	/** Text colour by repository path. */
	repoColors: Record<string, string>;
}

export const NO_FACTS: MainWindowFacts = {
	activeSession: null,
	names: {},
	promoted: [],
	unseen: [],
	delivered: {},
	repoColors: {},
};

export function mainWindowFacts(): MainWindowFacts {
	const facts: MainWindowFacts = { ...NO_FACTS, names: {}, promoted: [], unseen: [], delivered: {}, repoColors: {} };
	const deliveredTimes = agentsSection.deliveredTimes();
	for (const id of terminalsStore.getIds()) {
		const terminal = terminalsStore.get(id);
		const session = terminal?.sessionId;
		if (!session) continue;
		facts.names[session] = terminal.name;
		if (terminalsStore.state.activeId === id) facts.activeSession = session;
		if (globalWorkspaceStore.isPromoted(id)) facts.promoted.push(session);
		if (terminal.unseen) facts.unseen.push(session);
		const delivered = deliveredTimes.get(id);
		if (delivered !== undefined) facts.delivered[session] = delivered;
	}
	for (const path of Object.keys(repositoriesStore.state.repositories)) {
		const color = getRepoTextColor(path);
		if (color) facts.repoColors[path] = color;
	}
	return facts;
}

/** Rust's sessions as the rows of the Agents tab. The session ID stands in for the terminal ID. */
export function sessionInputs(
	sessions: SessionInfo[],
	repositories: Record<string, RepositoryState>,
	facts: MainWindowFacts,
): AgentInput[] {
	return sessions.map((session) => {
		const state = session.state;
		const owner = resolveRepoOwnerIn(session.cwd, repositories);
		const repo = owner ? repositories[owner.repoPath] : undefined;
		const workspace = owner?.workspaceId
			? repo?.workspaces[owner.workspaceId]
			: Object.values(repo?.workspaces ?? {}).find((entry) => entry.kind === "main");
		return {
			id: session.session_id,
			botId: botOfSession(session.session_id),
			name: facts.names[session.session_id] ?? session.display_name ?? state?.agent_type ?? "Terminal",
			repoPath: owner?.repoPath ?? null,
			repoName: repo?.displayName ?? null,
			branch: workspace?.branchName ?? session.worktree_branch,
			activity: state?.activity ?? null,
			intent: state?.agent_intent ?? null,
			lastActivityAt: state?.last_activity_ms ?? null,
			unseen: facts.unseen.includes(session.session_id),
			deliveredAt: facts.delivered[session.session_id] ?? null,
			details: {
				agentType: state?.agent_type ?? "shell",
				task: displayTask(state?.current_task, state?.agent_type),
				subTasks: state?.active_sub_tasks ?? 0,
				lastError: state?.last_error ?? null,
				lastPrompt: state?.last_prompt ?? null,
				folder: folderName(session.cwd),
			},
		};
	});
}
