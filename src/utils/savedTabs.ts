import { AGENTS } from "../agents";
import { appLogger } from "../stores/appLogger";
import { paneLayoutStore } from "../stores/paneLayout";
import { repositoriesStore } from "../stores/repositories";
import { type TerminalData, terminalsStore } from "../stores/terminals";
import { rpc } from "../transport";
import { getRepoConnection } from "../transportRuntime";
import type { SavedTerminal } from "../types";

/*
 * Owner of one fact: which tabs `savedTerminals` holds. A record leaves only when a
 * live tab replaces it or the tab is closed (`forgetSavedTerminal`). A client that
 * merely lost its session, or has not restored the tab yet, must not remove it.
 */

/** A prompt is persisted only to remind the user what the tab was doing; the whole
 *  text would bloat repositories.json, which is rewritten every 30s. */
const SAVED_PROMPT_MAX_CHARS = 300;

/** Frontend ids differ between clients, so the stable UUID decides when both have one. */
type TabIdentity = Pick<TerminalData, "id" | "tuicSession">;

function isSameTab(saved: SavedTerminal, tab: TabIdentity): boolean {
	return saved.tuicSession && tab.tuicSession ? saved.tuicSession === tab.tuicSession : saved.frontendId === tab.id;
}

function openTabs(): TerminalData[] {
	return terminalsStore.getIds().flatMap((id) => terminalsStore.get(id) ?? []);
}

/** Plain shell tabs have nothing to resume. A suspended tab is the exception: the
 *  user kept it on purpose. */
function isRestorable(saved: SavedTerminal): boolean {
	return saved.agentType != null || saved.suspended === true;
}

function withoutTabs(saved: SavedTerminal[], tabs: TerminalData[]): SavedTerminal[] {
	return saved.filter((record) => !tabs.some((tab) => isSameTab(record, tab)));
}

/** Saved tabs of a workspace that no open tab stands for, so a restore cannot
 *  duplicate one. Remote tabs return from live sessions, never from a recreate. */
export function unrestoredTabs(repoPath: string, workspaceId: string): SavedTerminal[] {
	if (getRepoConnection(repoPath)) return [];
	const saved = repositoriesStore.getWorkspace(repoPath, workspaceId)?.savedTerminals ?? [];
	return withoutTabs(saved.filter(isRestorable), openTabs());
}

/** Another client's PTY can arrive as a second tab of one identity. Only one is saved, or a
 *  restart would restore the tab twice. The PTY's tab does not know its agent while the
 *  resume offer is open, so it replaces the restored tab only once it can be resumed. */
function savesIdentity(tab: TerminalData, tabs: TerminalData[]): boolean {
	if (!tab.tuicSession) return true;
	const twins = tabs.filter((other) => other.tuicSession === tab.tuicSession);
	const kept =
		twins.find((twin) => twin.sessionId && twin.agentSessionId && !twin.resumePending) ??
		twins.find((twin) => twin.agentType) ??
		twins[0];
	return kept?.id === tab.id;
}

/** Collect terminal metadata from all repos/branches for persistence */
export function collectTerminalSnapshots(): Map<string, Map<string, SavedTerminal[]>> {
	const snapshots = new Map<string, Map<string, SavedTerminal[]>>();
	// A tab parked outside every workspace is saved nowhere else, so its record stays.
	const placed = openTabs().filter((tab) => repositoriesStore.findOwnerForTerminal(tab.id));
	const allSaved = repositoriesStore
		.getPaths()
		.flatMap((path) => Object.values(repositoriesStore.get(path)?.workspaces ?? {}))
		.flatMap((workspace) => workspace.savedTerminals ?? []);

	for (const repoPath of repositoriesStore.getPaths()) {
		const branchMap = new Map<string, SavedTerminal[]>();
		for (const [workspaceId, branch] of Object.entries(repositoriesStore.get(repoPath)?.workspaces ?? {})) {
			const previous = branch.savedTerminals ?? [];
			if (branch.terminals.length === 0) {
				// Not opened yet: drop only the records of tabs that moved to another workspace.
				const kept = withoutTabs(previous, placed);
				if (kept.length < previous.length) branchMap.set(workspaceId, kept);
				continue;
			}

			const saved: SavedTerminal[] = [];
			for (const termId of branch.terminals) {
				const t = terminalsStore.get(termId);
				if (!t || !savesIdentity(t, placed)) continue;
				if (t.sessionId && !t.suspended)
					void rpc("suspended_session_action", {
						sessionId: t.sessionId,
						repoPath: t.repoPath,
						cwd: t.cwd,
						request: {
							action: "sync",
							sessionId: t.sessionId,
							metadata: {
								name: t.name,
								agentSessionId: t.agentSessionId,
								agentLaunchCommand: t.agentLaunchCommand,
								paneSlot: paneLayoutStore.getGroupForTab(termId),
							},
						},
					}).catch((error) => appLogger.warn("terminal", "Failed to sync suspend metadata", { error: String(error) }));
				const record = allSaved.find((candidate) => isSameTab(candidate, t));
				// Another client restored this tab and holds its resume offer; here it is only
				// a shell. That says the saved agent ended only if it ran in this same PTY.
				const offeredElsewhere = t.sessionId && !t.agentType && !t.restoredIdentity;
				if (offeredElsewhere && record?.agentType && record.sessionId !== t.sessionId) {
					saved.push({ ...record, frontendId: t.id });
					continue;
				}
				// A lost connection or an unanswered resume offer clears the tab's agent
				// fields. Neither says the saved agent is gone, so its record still counts.
				// The same holds until the resumed agent runs, unless the tab has an agent that
				// can be resumed by itself.
				const unverified = t.resumePending && !(t.agentType && t.agentSessionId);
				const replacesSaved =
					t.suspended || (t.sessionId !== null && !t.pendingResumeCommand && !t.pendingInitCommand && !unverified);
				const agent = replacesSaved ? t : (record ?? t);
				saved.push({
					frontendId: t.id,
					sessionId: agent.sessionId ?? null,
					name: t.name,
					nameIsCustom: t.nameIsCustom,
					nameFromSpawn: t.nameFromSpawn,
					cwd: t.cwd,
					fontSize: t.fontSize,
					agentType: agent.agentType,
					agentSessionId: agent.agentSessionId ?? null,
					tuicSession: t.tuicSession ?? null,
					agentLaunchCommand: agent.agentLaunchCommand ?? null,
					alias: t.alias ?? null,
					agentIntent: t.agentIntent ?? null,
					lastPrompt: t.lastPrompt ? t.lastPrompt.slice(0, SAVED_PROMPT_MAX_CHARS) : null,
					suspended: t.suspended,
				});
			}
			if (!getRepoConnection(repoPath)) saved.push(...withoutTabs(previous.filter(isRestorable), placed));
			if (saved.length > 0) branchMap.set(workspaceId, saved);
		}
		if (branchMap.size > 0) snapshots.set(repoPath, branchMap);
	}

	return snapshots;
}

export function savedRecord(tab: TabIdentity): SavedTerminal | undefined {
	return repositoriesStore
		.getPaths()
		.flatMap((path) => Object.values(repositoriesStore.get(path)?.workspaces ?? {}))
		.flatMap((workspace) => workspace.savedTerminals ?? [])
		.find((candidate) => isSameTab(candidate, tab));
}

/** Accept the resume offer and return its command. Another program of the agent may have run
 *  in the tab since the restore and cleared the session id; the saved record still has it. */
export function acceptResumeOffer(terminalId: string): string | null {
	const tab = terminalsStore.get(terminalId);
	const command = tab?.pendingResumeCommand;
	if (!command) return null;
	const record = savedRecord(tab);
	terminalsStore.update(terminalId, {
		pendingResumeCommand: null,
		resumePending: true,
		agentSessionId: record ? (record.agentSessionId ?? null) : tab.agentSessionId,
	});
	return command;
}

/** Whether the offer starts the agent without a conversation: no id is known, and the resume
 *  command of the agent is its bare program. The saved record answers, because an idle shell
 *  clears the agent of the tab while the offer is open. */
export function resumeOfferStartsNew(terminalId: string): boolean {
	const tab = terminalsStore.get(terminalId);
	if (!tab?.pendingResumeCommand) return false;
	const { agentType, agentSessionId } = savedRecord(tab) ?? tab;
	return !!agentType && !agentSessionId && AGENTS[agentType].resumeCommand === AGENTS[agentType].binary;
}

/** Refuse the resume offer. The save is immediate: a client that goes away first would
 *  leave the agent in the file, and the next start would offer it again. The offer stays
 *  open next to an agent started by hand, so a session id found for that agent stays. */
export function dismissResumeOffer(terminalId: string): void {
	const tab = terminalsStore.get(terminalId);
	if (!tab) return;
	const foundByHand = tab.agentType && tab.agentSessionId !== savedRecord(tab)?.agentSessionId;
	terminalsStore.update(terminalId, {
		pendingResumeCommand: null,
		resumePending: false,
		agentSessionId: foundByHand ? tab.agentSessionId : null,
	});
	repositoriesStore.snapshotTerminals(collectTerminalSnapshots());
}

/** A closed tab must not come back after a restart. Call before the tab leaves the store. */
export function forgetSavedTerminal(terminalId: string): void {
	const tab = terminalsStore.get(terminalId);
	if (!tab) return;
	for (const repoPath of repositoriesStore.getPaths()) {
		for (const [workspaceId, workspace] of Object.entries(repositoriesStore.get(repoPath)?.workspaces ?? {})) {
			const saved = workspace.savedTerminals ?? [];
			const kept = withoutTabs(saved, [tab]);
			if (kept.length < saved.length) repositoriesStore.setWorkspace(repoPath, workspaceId, { savedTerminals: kept });
		}
	}
}
