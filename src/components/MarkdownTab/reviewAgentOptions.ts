/** One choice of the markdown tab's review-agent picker. */
export interface ReviewAgentOption {
	sessionId: string;
	label: string;
}

interface TerminalIdentity {
	sessionId?: string | null;
	tuicSession?: string | null;
	parentSession?: string | null;
}

/** Native options drop leading spaces; non-breaking ones keep a deeper worker indented. */
const INDENT = "\u00a0\u00a0\u00a0";

/**
 * Order the picker so every worker follows the agent that spawned it, marked with "↳",
 * and name the agent that opened the file. A worker whose parent is not offered (another
 * repository, closed) stays top level; a parent cycle cannot hide an agent.
 */
export function arrangeReviewAgents(
	agents: readonly ReviewAgentOption[],
	terminals: readonly (TerminalIdentity | null | undefined)[],
	openerTuicSession: string | undefined,
	openedLabel: string,
): ReviewAgentOption[] {
	const bySession = new Map<string, TerminalIdentity>();
	for (const terminal of terminals) if (terminal?.sessionId) bySession.set(terminal.sessionId, terminal);
	const owner = new Map<string, string>();
	for (const agent of agents) {
		owner.set(agent.sessionId, agent.sessionId);
		const tuic = bySession.get(agent.sessionId)?.tuicSession;
		if (tuic) owner.set(tuic, agent.sessionId);
	}
	const children = new Map<string, ReviewAgentOption[]>();
	const roots: ReviewAgentOption[] = [];
	for (const agent of agents) {
		const parentId = bySession.get(agent.sessionId)?.parentSession;
		const parent = parentId ? owner.get(parentId) : undefined;
		if (parent && parent !== agent.sessionId) children.set(parent, [...(children.get(parent) ?? []), agent]);
		else roots.push(agent);
	}
	const opener = openerTuicSession ? owner.get(openerTuicSession) : undefined;
	const out: ReviewAgentOption[] = [];
	const placed = new Set<string>();
	const place = (agent: ReviewAgentOption, depth: number) => {
		if (placed.has(agent.sessionId)) return;
		placed.add(agent.sessionId);
		const prefix = depth > 0 ? `${INDENT.repeat(depth - 1)}↳ ` : "";
		const suffix = agent.sessionId === opener ? ` · ${openedLabel}` : "";
		out.push({ sessionId: agent.sessionId, label: `${prefix}${agent.label}${suffix}` });
		for (const child of children.get(agent.sessionId) ?? []) place(child, depth + 1);
	};
	for (const root of roots) place(root, 0);
	// Agents only reachable through a parent cycle still appear, at the top level.
	for (const agent of agents) place(agent, 0);
	return out;
}
