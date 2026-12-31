import type { HandReceipt } from "../../stores/handTo";
import type { AcpStreamFrame } from "../../types/acp";

export interface BotInput {
	name: string;
	botType: "orchestrator" | "architect";
	harness: string;
	runConfig: { name: string; command: string; args: string[]; model?: string; env?: Record<string, string> };
	repositoryScope: "all_registered_read_write" | "all_registered_read";
	workingFolder?: string;
	notesFolder: string;
	boundary: string;
	triggersPaused: boolean;
	contractVersion: string;
	currentSessionBinding: string | null;
	/** Absent for a program that keeps its own settings, and for an older bot until its next start. */
	permissionMode?: PermissionMode | null;
}
export type PermissionMode = "ask" | "edits" | "auto" | "full";
export interface Bot extends BotInput {
	id: string;
	/** The mode is the one that the bot had before it got a setting of its own. */
	permissionKept?: boolean;
}
export interface BotCrewMember {
	id: string;
	name: string;
	state: string;
	intent: string | null;
	workItem: string | null;
	lost: boolean;
}
/** What stops the bot now, from the backend. */
export interface BotProblem {
	text: string;
	/** Set when the program is not installed: no message can start the bot. */
	missing: { agent: string; executable: string; installCommand: string | null } | null;
}
export interface BotWorkspace {
	bot: Bot;
	pendingHands: HandReceipt[];
	crew: BotCrewMember[];
	triggerHealth: string;
	problem?: BotProblem | null;
	context: string;
	contextPercent: number | null;
	/** Field names only: active launch values stay in the backend. */
	settingsState?: { hasLaunchSnapshot: boolean; pendingSettings: string[]; comparisonAvailable: boolean };
	gates: { runId: string; checkId: string; script: string; exitCode: number; durationMs: number }[];
	workflowRuns: {
		id: string;
		title: string;
		status: string;
		workItem: { source: string; id: string } | null;
		implementers: { id: string; name: string; status: string }[];
	}[];
}
export interface HistorySection {
	key: string;
	anchor: string | null;
	sessionId: string;
	createdMs: number;
	divider: { kind: "rotation"; previousSession: string; carried: string } | { kind: "needsYou"; reason: string } | null;
	items: ({ kind: "event"; frame: AcpStreamFrame } | { kind: "unread" } | { kind: "needsYou"; reason: string })[];
}
