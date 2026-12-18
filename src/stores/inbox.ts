import { createMemo, createRoot, createSignal } from "solid-js";
import { revealWaitingItem } from "../hooks/useWaitingItems";
import type { SessionInfo, SessionState } from "../mobile/useSessions";
import { subscribeEvents } from "../transport";
import { agentsSection } from "./agentsSection";
import type { InboxEntry, InboxStore, MobileInboxSource } from "./inboxTypes";
import { mcpPopupStore } from "./mcpPopup";
import { mdTabsStore } from "./mdTabs";
import { progressStore } from "./progress";
import { remoteConnectionsStore } from "./remoteConnections";
import { repositoriesStore } from "./repositories";
import { terminalsStore } from "./terminals";
import { type WaitingItem, waitingItemsStore } from "./waitingItems";

const [mobileSources, setMobileSources] = createSignal<MobileInboxSource[]>([]);
const mobileSource = () => mobileSources().at(-1);
const mobile = () => !!mobileSource() || location.pathname.startsWith("/mobile");
const line = (text: string) => text.replace(/\s+/g, " ").trim();
const projectName = (path: string) =>
	repositoriesStore.get(path)?.displayName ?? path.split(/[\\/]/).filter(Boolean).pop() ?? path;
function terminalForSession(sessionId: string, connectionId: string | null): string | undefined {
	return terminalsStore.getIds().find((id) => {
		const terminal = terminalsStore.get(id);
		return terminal?.sessionId === sessionId && (terminal.connectionId ?? null) === connectionId;
	});
}
function openSession(sessionId: string, connectionId: string | null): void {
	if (mobileSource()) {
		mobileSource()?.onNavigate(sessionId);
		return;
	}
	if (mobile()) {
		location.assign(`/mobile/session/${encodeURIComponent(sessionId)}`);
		return;
	}
	const id = terminalForSession(sessionId, connectionId);
	if (id) void import("../utils/navigateToTerminal").then(({ navigateToTerminal }) => navigateToTerminal(id));
}
function openBot(id: string, name: string): void {
	if (mobile()) location.assign(`/mobile?bot=${encodeURIComponent(id)}`);
	else mdTabsStore.addBot(id, name);
}
function openWaiting(item: WaitingItem): void {
	if (item.kind === "bot" && item.bot) {
		openBot(item.bot.id, item.bot.name);
	} else if (item.target?.type === "question") {
		openBot(item.target.ticket.botId, item.bot?.name ?? item.title);
	} else revealWaitingItem(item, { mobile: mobile() });
}

// The mobile owner supplies its existing live session accessor and navigation;
// desktop uses agentsSection/terminalsStore. Both project through buildEntries.
let holders = 0;
let epoch = 0;
let stop: (() => void) | undefined;
function retain(source?: MobileInboxSource): () => void {
	if (source) setMobileSources((current) => [...current, source]);
	if (++holders === 1) {
		const owner = ++epoch;
		const releaseWaiting = waitingItemsStore.retain({ health: true });
		const releaseProgress = progressStore.retainInbox();
		void mcpPopupStore.refreshStatus();
		let unsubscribe: (() => void) | undefined;
		void subscribeEvents(
			{ "upstream-status-changed": () => void mcpPopupStore.refreshStatus() },
			{ onResync: () => void mcpPopupStore.refreshStatus() },
		)
			.then((release) => {
				if (owner !== epoch) release();
				else unsubscribe = release;
			})
			.catch(() => {
				/* The owning projections retain their own failure state. */
			});
		stop = () => {
			unsubscribe?.();
			releaseWaiting();
			releaseProgress();
		};
	}
	let released = false;
	return () => {
		if (released) return;
		released = true;
		if (source) setMobileSources((current) => current.filter((entry) => entry !== source));
		if (--holders === 0) {
			epoch++;
			stop?.();
			stop = undefined;
		}
	};
}

function buildEntries(previous: InboxEntry[] = []): InboxEntry[] {
	const result: InboxEntry[] = [];
	const snapshot = waitingItemsStore.snapshot();
	for (const item of snapshot?.items ?? []) {
		result.push({
			id: `waiting:${item.id}`,
			section: "answer",
			name: item.bot?.name ?? item.title,
			bot: !!item.bot,
			project: projectName(item.project) || (item.bot ? "Bots" : "Fabbrica"),
			status: item.kind,
			timeMs: item.target?.type === "question" ? item.target.ticket.createdMs : 0,
			preview: line(item.detail || item.title),
			unread: false,
			waiting: item,
			open: () => openWaiting(item),
		});
	}
	for (const item of snapshot?.resolved ?? []) {
		const ticket = item.target?.type === "question" ? item.target.ticket : undefined;
		const id = `question-result:${JSON.stringify([item.connectionId ?? null, item.id, ticket?.answeredMs ?? null])}`;
		result.push({
			id,
			section: "read",
			name: item.bot?.name ?? item.title,
			bot: !!item.bot,
			project: projectName(item.project) || (item.bot ? "Bots" : "Fabbrica"),
			status: "answer",
			timeMs: ticket?.answeredMs ?? ticket?.createdMs ?? 0,
			preview: line(ticket?.answer ?? item.detail),
			unread: !progressStore.inboxIsRead(id),
			waiting: item,
			open: () => {
				setRead(id, true);
				openWaiting(item);
			},
		});
	}
	for (const entry of progressStore.inboxEntries()) {
		const id = progressStore.inboxId(entry);
		const termId = entry.ptyId ? terminalForSession(entry.ptyId, entry.originConnectionId ?? null) : undefined;
		const terminal = termId ? terminalsStore.get(termId) : undefined;
		const sourceBot = snapshot?.bots?.find((bot) => bot.children.some((child) => child.id === entry.ptyId));
		result.push({
			id,
			section: "read",
			name: terminal?.name ?? entry.agentName ?? sourceBot?.name ?? "Agent",
			bot: !!sourceBot,
			project: projectName(entry.project),
			status: entry.type,
			timeMs: entry.createdAtMs,
			preview: line(entry.text),
			unread: progressStore.inboxUnread(entry),
			open: () => {
				setRead(id, true);
				progressStore.openEntry(entry);
				mobileSource()?.onProgress?.();
				if (!mobile() && termId)
					void import("../utils/navigateToTerminal").then(({ navigateToTerminal }) => navigateToTerminal(termId));
			},
		});
	}

	// Reuse the section's authoritative agent grouping, including nested workers.
	const overview = mobileSource() ? { active: [], delivered: [], needsYou: [] } : agentsSection.overview();
	const rows = [
		...overview.active,
		...overview.delivered,
		...overview.needsYou.flatMap((item) => (item.type === "agent" || item.type === "report" ? [item.row] : [])),
	];
	const seen = new Set<string>();
	const seenSessionIds = new Set<string>();
	function addAgent(
		session: Pick<SessionInfo, "session_id" | "cwd" | "display_name"> & { state?: Partial<SessionState> },
		connectionId: string | null,
		terminalId?: string,
	): void {
		const key = JSON.stringify([connectionId, session.session_id]);
		if (seen.has(key)) return;
		seen.add(key);
		const state = session.state;
		if (!state || (!state.agent_type && !state.awaiting_input && !state.queued_commands)) return;
		const question = state.activity === "question" || (state.activity == null && state.awaiting_input === true);
		const waiting = question || state.activity === "error";
		const status = waiting
			? question
				? "waiting"
				: "error"
			: state.queued_commands
				? "queued"
				: state.activity === "busy"
					? "working"
					: state.activity === "background" || state.background_work
						? "waiting"
						: state.agent_state === "starting"
							? "queued"
							: null;
		if (!status) return;
		seenSessionIds.add(session.session_id);
		const name = session.display_name ?? state.agent_type ?? "Terminal";
		result.push({
			id: `agent:${key}`,
			section: waiting ? "answer" : "activity",
			name,
			bot: false,
			project: projectName(session.cwd ?? "") || "Terminal",
			status,
			timeMs: state.last_activity_ms ?? 0,
			preview: line(state.question_text ?? state.last_error ?? state.agent_intent ?? state.current_task ?? status),
			unread: false,
			open: () => {
				if (terminalId && !mobile())
					void import("../utils/navigateToTerminal").then(({ navigateToTerminal }) => navigateToTerminal(terminalId));
				else openSession(session.session_id, connectionId);
			},
		});
	}
	function visit(row: (typeof rows)[number]): void {
		const term = terminalsStore.get(row.agent.id);
		if (term?.sessionId)
			addAgent(
				{
					session_id: term.sessionId,
					cwd: term.repoPath,
					display_name: term.name,
					state: {
						agent_type: term.agentType ?? undefined,
						activity: term.sessionActivity ?? undefined,
						awaiting_input: term.awaitingInput !== null,
						question_text: term.questionText ?? undefined,
						last_error: term.lastError ?? undefined,
						agent_intent: term.agentIntent ?? undefined,
						current_task: term.currentTask ?? undefined,
						background_work: term.backgroundWork,
						queued_commands: term.queuedCommands,
						agent_state: term.agentState ?? undefined,
						last_activity_ms: term.lastActivityAt ?? 0,
					},
				},
				term.connectionId ?? null,
				term.id,
			);
		for (const child of row.children) visit(child);
	}
	for (const row of rows) visit(row);
	for (const session of mobileSource()?.sessions ?? []) addAgent(session, null);
	for (const bot of snapshot?.bots ?? []) {
		if (bot.status === "working" || bot.status === "waiting")
			result.push({
				id: `bot:${bot.id}`,
				section: "activity",
				name: bot.name,
				bot: true,
				project: "Bots",
				status: bot.status,
				timeMs: 0,
				preview: line(bot.detail ?? bot.status),
				unread: false,
				open: () => openBot(bot.id, bot.name),
			});
		for (const child of bot.children) {
			if (child.status !== "working" && child.status !== "waiting") continue;
			if (seenSessionIds.has(child.id)) continue;
			result.push({
				id: `bot-worker:${bot.id}:${child.id}`,
				section: "activity",
				name: child.name,
				bot: true,
				project: bot.name,
				status: child.status,
				timeMs: 0,
				preview: child.reference ? `${child.reference.source}: ${child.reference.id}` : child.status,
				unread: false,
				open: () => openBot(bot.id, bot.name),
			});
		}
	}
	for (const connection of Object.values(remoteConnectionsStore.getConnections())) {
		if (!connection.connection.enabled || !["error", "unauthenticated", "disconnected"].includes(connection.status))
			continue;
		result.push({
			id: `connection:${connection.connection.id}`,
			section: "answer",
			name: connection.connection.name,
			bot: false,
			project: "Remote",
			status: "restore",
			timeMs: 0,
			preview: line(connection.error ?? connection.updateNotice ?? "Restore connection"),
			unread: false,
			open: (openSettings) => {
				if (openSettings) openSettings("remote-machines");
				else if (mobileSource()?.onSettings) mobileSource()?.onSettings?.();
			},
		});
	}
	for (const source of [
		{ id: "local", name: "", upstreams: mcpPopupStore.state.status },
		...Object.entries(mcpPopupStore.state.remoteStatus).map(([id, source]) => ({ id, ...source })),
	]) {
		for (const upstream of source.upstreams) {
			if (!["failed", "needs_auth", "circuit_open"].includes(upstream.status)) continue;
			// The richer Fabbrica projection below carries its console/recovery reason.
			if (
				source.id === "local" &&
				upstream.name === "fabbrica" &&
				["connect", "unknown"].includes(snapshot?.fabbrica?.state ?? "")
			)
				continue;
			result.push({
				id: `upstream:${JSON.stringify([source.id, upstream.name])}`,
				section: "answer",
				name: upstream.name,
				bot: false,
				project: source.name || "MCP",
				status: "restore",
				timeMs: 0,
				preview: `Restore MCP connection: ${upstream.status.replaceAll("_", " ")}`,
				unread: false,
				open: (openSettings) => {
					if (openSettings) openSettings("mcp");
					else if (mobileSource()?.onSettings) mobileSource()?.onSettings?.();
					else mcpPopupStore.open();
				},
			});
		}
	}
	if (snapshot?.fabbrica?.state === "connect" || snapshot?.fabbrica?.state === "unknown")
		result.push({
			id: "connection:fabbrica",
			section: "answer",
			name: "Fabbrica",
			bot: false,
			project: "MCP",
			status: "restore",
			timeMs: 0,
			preview: line(snapshot.fabbrica.reason ?? "Authorize the Fabbrica server in Settings › MCP"),
			unread: false,
			open: (openSettings) => {
				if (openSettings) openSettings("mcp");
				else if (mobileSource()?.onSettings) mobileSource()?.onSettings?.();
				else mcpPopupStore.open();
			},
		});
	// Waiting and connection snapshots do not always include a creation time.
	// Keep the first observation while the same row is present, not the last refresh.
	const observed = new Map(previous.map((entry) => [entry.id, entry.timeMs]));
	const now = Date.now();
	for (const entry of result) {
		if (!entry.timeMs) {
			entry.timeMs = observed.get(entry.id) ?? now;
			entry.observed = true;
		}
	}
	return result.sort((a, b) => b.timeMs - a.timeMs || a.id.localeCompare(b.id));
}

let memo: (() => InboxEntry[]) | undefined;
function entries(): InboxEntry[] {
	memo ??= createRoot(() => createMemo(buildEntries, [] as InboxEntry[]));
	return memo();
}

function setRead(id: string, read: boolean): void {
	progressStore.setInboxRead(id, read);
}

export const inboxStore: InboxStore = {
	retain,
	answerCount: () => entries().filter((entry) => entry.section === "answer").length,
	entries,
	unreadCount: () => entries().filter((entry) => entry.section === "read" && entry.unread).length,
	loading: () => waitingItemsStore.loading() || progressStore.inboxLoading(),
	failed: () =>
		waitingItemsStore.failed() ||
		waitingItemsStore.liveFailed() ||
		progressStore.inboxFailed() ||
		!!waitingItemsStore.snapshot()?.warnings.length,
	setRead,
	markAllRead: () =>
		progressStore.setInboxReadsFor(
			entries()
				.filter((entry) => entry.section === "read")
				.map((entry) => entry.id),
			true,
		),
};
