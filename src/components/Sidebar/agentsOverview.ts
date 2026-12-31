import type { SessionActivity } from "../../utils/terminalVisualState";

/** How long a finished agent stays in Delivered before it leaves the section. */
export const DELIVERED_TTL_MS = 3 * 60_000;

/** What an agent row shows. Rendered from the backend `activity` (#3281-3a0d), never derived. */
export type AgentRowState = "waiting" | "blocked" | "stalled" | "working" | "idle" | "delivered";

export interface AgentInput {
	id: string;
	botId?: string;
	name: string;
	repoPath: string | null;
	repoName: string | null;
	branch: string | null;
	activity: SessionActivity | null;
	intent: string | null;
	lastActivityAt: number | null;
	unseen: boolean;
	/** Time of the last completion receipt seen in this window. */
	deliveredAt: number | null;
	/** Only in the Agents tab: the sidebar row would remount on each change of a task it does not show. */
	details?: AgentDetails;
}

/** What the Agents tab shows on a row and the sidebar does not. */
export interface AgentDetails {
	/** "shell" for a terminal without an agent. */
	agentType: string;
	task: string | null;
	subTasks: number;
	lastError: string | null;
	lastPrompt: string | null;
	/** Folder name, shown when no repository owns the session. */
	folder: string | null;
}

export type PrReason = "conflict" | "ci-failed" | "changes-requested" | "review-required" | "ready" | "external";

export interface PrInput {
	repoPath: string;
	repoName: string;
	branch: string;
	number: number;
	title: string;
	reason: PrReason;
	ci: "failed" | "pending" | "passed" | "none";
	updatedAt: number;
	/** The viewer authored it: their review-required waits on others, their conflict is theirs to fix. */
	mine: boolean;
}

export interface WaitingInput {
	id: string;
	kind:
		| "manual-check"
		| "workflow"
		| "fabbrica"
		| "outside-request"
		| "native"
		| "trigger"
		| "run-failed"
		| "run-timed-out"
		| "question"
		| "bot"
		| "lost-worker";
	title: string;
	detail: string;
	repoPath?: string;
	repoName?: string;
	since: number | null;
}

export interface AgentRow {
	agent: AgentInput;
	state: AgentRowState;
	/** PRs on this agent's branch: shown under the agent, never in Needs you. */
	prs: PrInput[];
	children: AgentRow[];
	/** Coordinator of a worker that is not under it: lifted into Needs you, or nested too deep. Shown as "orc-1 ›". */
	parentName: string | null;
	/** Workers of this coordinator that are in Needs you, shown as "1 in Needs you ↑". */
	waitingWorkers: number;
}

export type NeedsYouItem =
	| { type: "agent"; row: AgentRow }
	| { type: "report"; row: AgentRow }
	| { type: "waiting"; item: WaitingInput }
	| { type: "pr"; pr: PrInput }
	/** A repository with several PRs: its most urgent one, then a summary of the rest. */
	| { type: "pr-repo"; top: PrInput; others: number; reasons: ReasonCount[]; oldestAt: number };

export interface ReasonCount {
	reason: PrReason;
	count: number;
}

export interface AgentsOverview {
	needsYou: NeedsYouItem[];
	active: AgentRow[];
	delivered: AgentRow[];
	counts: {
		needsYou: number;
		working: number;
		blocked: number;
		prs: number;
		total: number;
		/** Agents in Active, workers included. */
		active: number;
		/** Needs-you items by kind, for the summary of a folded block. */
		needsYouKinds: { questions: number; reports: number; checks: number; prs: number };
		/** Active agents (workers included) by state, for the summary of a folded block. */
		activeStates: { blocked: number; working: number; idle: number };
	};
}

/** The Agents tab: every session once, workers under their coordinator or bot in any state. */
export interface AgentsTree {
	/** Workers by bot ID. */
	botWorkers: Record<string, AgentRow[]>;
	agents: AgentRow[];
	shells: AgentRow[];
	counts: { total: number; working: number; agents: number };
}

const RANK: Record<AgentRowState, number> = {
	waiting: 0,
	blocked: 1,
	stalled: 2,
	working: 3,
	idle: 4,
	delivered: 5,
};

export function agentRowState(agent: AgentInput, now: number): AgentRowState {
	switch (agent.activity) {
		case "question":
			return "waiting";
		case "error":
			return "blocked";
		case "stalled":
			return "stalled";
		case "busy":
		case "background":
			return "working";
	}
	if (agent.deliveredAt !== null && now - agent.deliveredAt < DELIVERED_TTL_MS) return "delivered";
	return "idle";
}

const needsAttention = (row: AgentRow) => row.state === "waiting" || row.state === "blocked";

const waitedSince = (row: AgentRow) => row.agent.lastActivityAt ?? Number.MAX_SAFE_INTEGER;

/** Most urgent first; a tie goes to the longest wait. */
function compareRows(a: AgentRow, b: AgentRow): number {
	return RANK[a.state] - RANK[b.state] || waitedSince(a) - waitedSince(b) || a.agent.name.localeCompare(b.agent.name);
}

/** A group takes the rank and the wait of its most urgent member. */
function groupKey(row: AgentRow): AgentRow {
	return [row, ...row.children].sort(compareRows)[0];
}

const newRow = (agent: AgentInput, now: number, prs: PrInput[] = []): AgentRow => ({
	agent,
	state: agentRowState(agent, now),
	prs,
	children: [],
	parentName: null,
	waitingWorkers: 0,
});

/** Order the workers. A coordinator's own completion does not mean its group is leaving. */
function settleGroup(row: AgentRow): void {
	row.children.sort(compareRows);
	const hasUnfinishedWorkers = row.waitingWorkers > 0 || row.children.some((child) => child.state !== "delivered");
	if (row.state === "delivered" && hasUnfinishedWorkers) row.state = "idle";
}

const byGroup = (a: AgentRow, b: AgentRow) => compareRows(groupKey(a), groupKey(b));

const prKey = (repoPath: string, branch: string) => `${repoPath}\n${branch}`;

/** Who must act next, most urgent first: you review, you fix, you merge, then others. */
export function prActionRank(pr: PrInput): number {
	if (!pr.mine) return pr.reason === "review-required" || pr.reason === "external" ? 0 : 3;
	if (pr.reason === "conflict" || pr.reason === "ci-failed" || pr.reason === "changes-requested") return 1;
	return pr.reason === "ready" ? 2 : 3;
}

const byAction = (a: PrInput, b: PrInput) => prActionRank(a) - prActionRank(b) || a.updatedAt - b.updatedAt;

/** Summary chips in a fixed order, so the same repository never reshuffles them. */
const REASON_ORDER: PrReason[] = ["review-required", "external", "conflict", "ci-failed", "changes-requested", "ready"];

/**
 * One row per repository: a single PR as itself, several as the most urgent one plus a
 * summary (other count, reasons, oldest age). The full list lives in the GitHub panel.
 * Repositories follow the rank of their top PR, then its age.
 */
function prItems(prs: PrInput[]): NeedsYouItem[] {
	const byRepo = new Map<string, PrInput[]>();
	for (const pr of [...prs].sort(byAction)) byRepo.set(pr.repoPath, [...(byRepo.get(pr.repoPath) ?? []), pr]);
	return [...byRepo.values()]
		.sort((a, b) => byAction(a[0], b[0]))
		.map((repoPrs): NeedsYouItem => {
			const [top] = repoPrs;
			if (repoPrs.length === 1) return { type: "pr", pr: top };
			const reasons = REASON_ORDER.map((reason) => ({
				reason,
				count: repoPrs.filter((pr) => pr.reason === reason).length,
			})).filter((entry) => entry.count > 0);
			return {
				type: "pr-repo",
				top,
				others: repoPrs.length - 1,
				reasons,
				oldestAt: Math.min(...repoPrs.map((pr) => pr.updatedAt || Number.MAX_SAFE_INTEGER)),
			};
		});
}

/**
 * Project the agents of every repository onto the three blocks of the sidebar
 * section. Pure: the caller passes the backend values; this only places them.
 */
export function buildAgentsOverview(
	agents: AgentInput[],
	prs: PrInput[],
	waiting: WaitingInput[],
	now: number,
	parentIdOf: (id: string) => string | undefined,
): AgentsOverview {
	const prsByBranch = new Map<string, PrInput[]>();
	for (const pr of prs) {
		const key = prKey(pr.repoPath, pr.branch);
		prsByBranch.set(key, [...(prsByBranch.get(key) ?? []), pr]);
	}
	const claimed = new Set<string>();
	const rows = new Map<string, AgentRow>();
	for (const agent of agents) {
		const key = agent.repoPath && agent.branch ? prKey(agent.repoPath, agent.branch) : null;
		const own = key ? (prsByBranch.get(key) ?? []) : [];
		if (key && own.length) claimed.add(key);
		rows.set(agent.id, newRow(agent, now, own));
	}

	// Question and error agents leave the tree for Needs you, so a long group can never scroll them
	// out of sight; their workers stay in Active as top-level rows.
	const waitingAgents = [...rows.values()].filter(needsAttention).sort(compareRows);
	const coordinatorOf = (row: AgentRow) => rows.get(parentIdOf(row.agent.id) ?? "");
	const parentOf = (row: AgentRow) => {
		const parent = coordinatorOf(row);
		return parent && !needsAttention(parent) ? parent : null;
	};
	// One level of nesting in the pinned view: deeper workers stay visible as roots.
	const roots: AgentRow[] = [];
	for (const row of rows.values()) {
		if (needsAttention(row)) {
			const parent = coordinatorOf(row);
			if (parent) {
				row.parentName = parent.agent.name;
				parent.waitingWorkers++;
			}
			continue;
		}
		if (row.agent.botId) continue;
		const parent = parentOf(row);
		if (parent && !parentOf(parent)) parent.children.push(row);
		else roots.push(row);
	}

	const reports: NeedsYouItem[] = [];
	const active: AgentRow[] = [];
	const delivered: AgentRow[] = [];
	for (const row of roots) {
		settleGroup(row);
		if (row.state === "delivered") delivered.push(row);
		else if (row.state === "idle" && row.agent.unseen && row.children.length === 0 && row.waitingWorkers === 0)
			reports.push({ type: "report", row });
		else active.push(row);
	}
	active.sort(byGroup);
	delivered.sort((a, b) => (b.agent.deliveredAt ?? 0) - (a.agent.deliveredAt ?? 0));

	const unclaimedPrs = prs.filter((pr) => !claimed.has(prKey(pr.repoPath, pr.branch)));
	const needsYou: NeedsYouItem[] = [
		...waitingAgents.map((row): NeedsYouItem => ({ type: "agent", row })),
		...waiting.map((item): NeedsYouItem => ({ type: "waiting", item })),
		...prItems(unclaimedPrs),
		...reports,
	];

	const all = [...rows.values()];
	const activeRows = active.flatMap((row) => [row, ...row.children]);
	return {
		needsYou,
		active,
		delivered,
		counts: {
			needsYou: waitingAgents.length + waiting.length + unclaimedPrs.length + reports.length,
			working: all.filter((row) => row.state === "working").length,
			blocked: all.filter((row) => row.state === "blocked" || row.state === "stalled").length,
			prs: unclaimedPrs.length,
			total: all.length,
			active: activeRows.length,
			needsYouKinds: {
				questions: waitingAgents.length,
				reports: reports.length,
				checks: waiting.length,
				prs: unclaimedPrs.length,
			},
			activeStates: {
				blocked: activeRows.filter((row) => row.state === "blocked" || row.state === "stalled").length,
				working: activeRows.filter((row) => row.state === "working").length,
				idle: activeRows.filter((row) => row.state !== "blocked" && row.state !== "stalled" && row.state !== "working")
					.length,
			},
		},
	};
}

/**
 * Project the same rows as one tree: a waiting or blocked worker stays under its coordinator.
 * An input whose agent type is "shell" goes to the terminals.
 */
export function buildAgentsTree(
	sessions: AgentInput[],
	now: number,
	parentIdOf: (id: string) => string | undefined,
): AgentsTree {
	const rows = new Map(sessions.map((session) => [session.id, newRow(session, now)]));
	const isShell = (row: AgentRow) => row.agent.details?.agentType === "shell";
	const parentOf = (row: AgentRow) => {
		const parent = rows.get(parentIdOf(row.agent.id) ?? "");
		return parent && !isShell(parent) ? parent : undefined;
	};
	const agents: AgentRow[] = [];
	const shells: AgentRow[] = [];
	const botWorkers: Record<string, AgentRow[]> = {};
	for (const row of rows.values()) {
		const parent = parentOf(row);
		if (row.agent.botId) {
			botWorkers[row.agent.botId] ??= [];
			botWorkers[row.agent.botId].push(row);
		} else if (isShell(row)) shells.push(row);
		// One level of nesting, as in the sidebar.
		else if (parent && !parent.agent.botId && !parentOf(parent)) parent.children.push(row);
		else {
			row.parentName = parent?.agent.name ?? null;
			agents.push(row);
		}
	}
	for (const row of agents) settleGroup(row);
	agents.sort(byGroup);
	shells.sort((a, b) => a.agent.name.localeCompare(b.agent.name));
	for (const workers of Object.values(botWorkers)) workers.sort(compareRows);
	const all = [...rows.values()];
	return {
		botWorkers,
		agents,
		shells,
		counts: {
			total: all.length,
			working: all.filter((row) => row.state === "working").length,
			agents: agents.reduce((count, row) => count + 1 + row.children.length, 0),
		},
	};
}
