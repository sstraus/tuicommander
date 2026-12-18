import { createMemo, createRoot, createSignal } from "solid-js";
import {
	type AgentInput,
	type AgentsOverview,
	buildAgentsOverview,
	DELIVERED_TTL_MS,
	type NeedsYouItem,
	type PrInput,
	type PrReason,
	type WaitingInput,
} from "../components/Sidebar/agentsOverview";
import { onSessionCompletion } from "../hooks/useAgentPolling";
import { prReadinessOf } from "../utils/prReadiness";
import { reconcileById, sameData } from "../utils/reconcileById";
import { githubStore } from "./github";
import { repositoriesStore } from "./repositories";
import { terminalsStore } from "./terminals";
import { uiStore } from "./ui";
import { type WaitingItem, waitingItemsStore } from "./waitingItems";

/** Collapsed state and divider heights are remembered per window (sessionStorage). */
const COLLAPSED_KEY = "tuic.agentsSection.collapsed";
const HEIGHT_KEY = "tuic.agentsSection.height";
const NEEDS_HEIGHT_KEY = "tuic.agentsSection.needsHeight";
const GROUPS_KEY = "tuic.agentsSection.collapsedGroups";

function readSession(key: string): string | null {
	try {
		return sessionStorage.getItem(key);
	} catch {
		return null;
	}
}
function writeSession(key: string, value: string | null): void {
	try {
		if (value === null) sessionStorage.removeItem(key);
		else sessionStorage.setItem(key, value);
	} catch {
		// Storage unavailable (private mode): the state lives for this page only.
	}
}

const [collapsed, setCollapsedSignal] = createSignal(readSession(COLLAPSED_KEY) === "1");
/** A divider height remembered per window; null is the natural height up to the cap. */
function storedHeightSignal(key: string): [() => number | null, (value: number | null) => void] {
	const stored = Number(readSession(key));
	const [value, setValue] = createSignal<number | null>(stored > 0 ? stored : null);
	return [
		value,
		(next) => {
			setValue(next);
			writeSession(key, next === null ? null : String(Math.round(next)));
		},
	];
}
const [height, setHeight] = storedHeightSignal(HEIGHT_KEY);
const [needsHeight, setNeedsHeight] = storedHeightSignal(NEEDS_HEIGHT_KEY);
const [collapsedGroups, setCollapsedGroups] = createSignal<Set<string>>(
	new Set((readSession(GROUPS_KEY) ?? "").split("\n").filter(Boolean)),
);
const [revealTick, setRevealTick] = createSignal(0);
const [now, setNow] = createSignal(Date.now());
const [deliveredAt, setDeliveredAt] = createSignal<ReadonlyMap<string, number>>(new Map());

/** A completion receipt arrived: the agent shows in Delivered for its lifetime. */
function noteDelivered(termId: string, at: number): void {
	setDeliveredAt((prev) => new Map(prev).set(termId, at));
}

let stopTracking: (() => void) | undefined;
/** Record completion receipts and tick the clock that ages Delivered rows. Idempotent. */
function track(): void {
	if (stopTracking) return;
	const unsubscribe = onSessionCompletion((termId) => noteDelivered(termId, Date.now()));
	const timer = setInterval(() => setNow(Date.now()), 30_000);
	stopTracking = () => {
		unsubscribe();
		clearInterval(timer);
		stopTracking = undefined;
	};
}

const PR_REASONS: Partial<Record<ReturnType<typeof prReadinessOf>, PrReason>> = {
	conflict: "conflict",
	"ci-failed": "ci-failed",
	"changes-requested": "changes-requested",
	"review-required": "review-required",
	ready: "ready",
};

function prInputs(): PrInput[] {
	const out: PrInput[] = [];
	const login = githubStore.state.viewerLogin;
	for (const repo of Object.values(repositoriesStore.state.repositories)) {
		for (const pr of githubStore.getAllOpenPrs(repo.path)) {
			if (pr.is_draft) continue;
			const kind = prReadinessOf(pr);
			const reason: PrReason | undefined =
				pr.is_cross_repository && (kind === "review-required" || kind === "open") ? "external" : PR_REASONS[kind];
			if (!reason) continue;
			const checks = pr.checks;
			out.push({
				repoPath: repo.path,
				repoName: repo.displayName,
				branch: pr.branch,
				number: pr.number,
				title: pr.title,
				reason,
				ci: !checks?.total ? "none" : checks.failed ? "failed" : checks.pending ? "pending" : "passed",
				updatedAt: Date.parse(pr.updated_at) || 0,
				mine: !!login && pr.author === login,
			});
		}
	}
	return out;
}

/** Repository and branch that show an agent in the sidebar tree. */
function placement(id: string) {
	const repoPath = repositoriesStore.getRepoPathForTerminal(id);
	const repo = repoPath ? repositoriesStore.state.repositories[repoPath] : undefined;
	const workspace = repo && Object.values(repo.workspaces).find((ws) => ws.terminals.includes(id));
	return { repoPath, repoName: repo?.displayName ?? null, branchName: workspace?.branchName ?? null };
}

function agentInputs(): AgentInput[] {
	const delivered = deliveredAt();
	const out: AgentInput[] = [];
	for (const id of terminalsStore.getIds()) {
		const term = terminalsStore.get(id);
		if (!term?.agentType) continue;
		const where = placement(id);
		out.push({
			id,
			botId: waitingItemsStore
				.snapshot()
				?.bots?.find((bot) => bot.children.some((child) => child.id === term.sessionId))?.id,
			name: term.name,
			repoPath: where.repoPath,
			repoName: where.repoName,
			branch: where.branchName,
			activity: term.sessionActivity ?? null,
			intent: term.agentIntent,
			lastActivityAt: term.lastActivityAt,
			unseen: term.unseen,
			deliveredAt: delivered.get(id) ?? null,
		});
	}
	return out;
}

function waitingKind(item: WaitingItem): WaitingInput["kind"] {
	switch (item.kind) {
		case "manual_check":
			return "manual-check";
		case "outside_request":
			return "outside-request";
		case "workflow":
			return "workflow";
		case "acp_permission":
		case "acp_question":
			return "native";
		case "trigger_error":
			return "trigger";
		case "question_ticket":
			return "question";
		case "bot":
			return "bot";
		case "lost_worker":
			return "lost-worker";
		default:
			return "fabbrica";
	}
}

function waitingInputs(): WaitingInput[] {
	return (waitingItemsStore.snapshot()?.items ?? []).map((item) => ({
		id: item.id,
		kind: waitingKind(item),
		title: item.title,
		detail: item.kind === "manual_check" ? (item.story?.title ?? item.detail) : item.detail,
		since: null,
	}));
}

let memo: (() => AgentsOverview) | undefined;

function needsYouKey(item: NeedsYouItem): string {
	switch (item.type) {
		case "agent":
		case "report":
			return `${item.type}:${item.row.agent.id}`;
		case "waiting":
			return `waiting:${item.item.id}`;
		case "pr":
			return `pr:${item.pr.repoPath}#${item.pr.number}`;
		case "pr-repo":
			return `pr-repo:${item.top.repoPath}`;
	}
}

export const agentsSection = {
	/** Release page-lifetime tracking when an isolated test page ends. */
	_testStopTracking(): void {
		stopTracking?.();
	},
	/** The section's three blocks. */
	overview(): AgentsOverview {
		track();
		memo ??= createRoot(() =>
			createMemo<AgentsOverview | undefined>((prev) => {
				const at = now();
				// Prune receipts older than the Delivered lifetime so the map stays bounded.
				const live = deliveredAt();
				if ([...live.values()].some((t) => at - t >= DELIVERED_TTL_MS))
					queueMicrotask(() =>
						setDeliveredAt((prev) => new Map([...prev].filter(([, t]) => Date.now() - t < DELIVERED_TTL_MS))),
					);
				const next = buildAgentsOverview(
					agentInputs(),
					prInputs(),
					waitingInputs(),
					at,
					terminalsStore.family().parentOf,
				);
				// Unchanged rows keep their object, so a keyed <For> does not remount them on every tick.
				return {
					needsYou: reconcileById(next.needsYou, prev?.needsYou, needsYouKey),
					active: reconcileById(next.active, prev?.active, (row) => row.agent.id),
					delivered: reconcileById(next.delivered, prev?.delivered, (row) => row.agent.id),
					counts: prev && sameData(prev.counts, next.counts) ? prev.counts : next.counts,
				};
			}, undefined),
		) as () => AgentsOverview;
		return memo();
	},
	/** Repository totals use the same items as the pinned section. */
	needsYouCountForRepo(repoPath: string): number {
		return agentsSection.overview().needsYou.reduce((count, item) => {
			if (item.type === "agent" || item.type === "report") return count + Number(item.row.agent.repoPath === repoPath);
			if (item.type === "pr") return count + Number(item.pr.repoPath === repoPath);
			if (item.type === "pr-repo" && item.top.repoPath === repoPath) return count + 1 + item.others;
			return count;
		}, 0);
	},
	now,
	noteDelivered,
	collapsed,
	setCollapsed(value: boolean): void {
		setCollapsedSignal(value);
		writeSession(COLLAPSED_KEY, value ? "1" : null);
	},
	/** Height of the agents list set by the lower divider. */
	height,
	setHeight,
	/** Height of the Needs you list set by the divider above it. */
	needsHeight,
	setNeedsHeight,
	isGroupCollapsed: (id: string) => collapsedGroups().has(id),
	toggleGroup(id: string): void {
		const next = new Set(collapsedGroups());
		if (!next.delete(id)) next.add(id);
		setCollapsedGroups(next);
		writeSession(GROUPS_KEY, [...next].join("\n") || null);
	},
	/** Expand the section and bring it into view: the bell links here. */
	reveal(): void {
		if (!uiStore.state.sidebarVisible) uiStore.toggleSidebar();
		agentsSection.setCollapsed(false);
		setRevealTick((n) => n + 1);
	},
	revealTick,
};
