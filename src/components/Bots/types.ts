import type { AcpStreamFrame } from "../../types/acp";

export interface BotInput {
	name: string;
	botType: "orchestrator" | "architect";
	harness: string;
	runConfig: { name: string; command: string; args: string[]; model?: string; env?: Record<string, string> };
	repositoryScope: "all_registered_read_write" | "all_registered_read";
	notesFolder: string;
	boundary: string;
	triggersPaused: boolean;
	contractVersion: string;
	currentSessionBinding: string | null;
}
export interface Bot extends BotInput {
	id: string;
}
export interface BotCrewMember {
	id: string;
	name: string;
	state: string;
	intent: string | null;
	workItem: string | null;
	lost: boolean;
}
export interface BotWorkspace {
	bot: Bot;
	crew: BotCrewMember[];
	triggerHealth: string;
	context: string;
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
