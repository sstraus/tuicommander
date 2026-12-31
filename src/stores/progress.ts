import { batch, createEffect, createRoot, createSignal, on } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { invoke } from "../invoke";
import { showNativeNotice } from "../services/nativeNotifications";
import { owningConnectionFor, subscribeEvents } from "../transport";
import { createRetry } from "../utils/createRetry";
import { type RemoteEventPayload, remoteEventOrigin } from "../utils/remoteEventOrigin";
import { notificationsStore } from "./notifications";
import { remoteConnectionsStore } from "./remoteConnections";
import { repositoriesStore } from "./repositories";
import { terminalsStore } from "./terminals";
import { toastsStore } from "./toasts";

export type ProgressKind = "done" | "blocked" | "intent" | "delegated" | "message" | "question" | "answer";

export interface ProgressEntry {
	/** Client-owned backend scope; null is the local connection, never inferred at reply time. */
	originConnectionId?: string | null;
	question?: { kind: "yes_no" };
	replyTargetAvailable?: boolean;
	answered?: boolean;
	id: number;
	project: string;
	ptyId?: string;
	createdAtMs: number;
	type: ProgressKind;
	text: string;
	step?: string;
	agentName?: string;
	/** The terminal a `delegated` or `message` entry points at. */
	targetPtyId?: string;
	targetName?: string;
}

export type FlowState = "busy" | "idle" | "awaiting" | "closed" | "running" | "done" | "interrupted";

export interface FlowParticipant {
	id: string;
	kind: "terminal" | "subagent";
	title: string;
	agentType?: string;
	state: FlowState;
	parent?: string;
	intent?: string;
	toolCalls: number;
	ptyId: string;
	agentId?: string;
}

export interface FlowDetailRef {
	ptyId: string;
	agentId: string;
	part: "prompt" | "report";
}

export type FlowEventKind =
	| "intent"
	| "done"
	| "blocked"
	| "delegated"
	| "message"
	| "subagent_spawn"
	| "subagent_return";

export interface FlowEvent {
	/** Stable across refreshes; the view keys expanded rows by it, never by position. */
	id: string;
	kind: FlowEventKind;
	from: string;
	to?: string;
	summary: string;
	/** The whole journal text, when the summary is shorter. */
	text?: string;
	/** Where the whole text of a subagent arrow is fetched from. */
	detail?: FlowDetailRef;
	step?: string;
	atMs: number;
}

export interface ProgressFlow {
	project: string;
	warnings: string[];
	participants: FlowParticipant[];
	events: FlowEvent[];
	truncated: boolean;
}

export type ProgressView = "list" | "flow";

export interface ProjectFlowState {
	data?: ProgressFlow;
	loading: boolean;
	error: string | null;
}

export interface ProgressList {
	project: string;
	entries: ProgressEntry[];
	total: number;
	nextCursor: number | null;
	ptyIds: string[];
	lastViewedMs?: number;
}

export interface ProgressRecordedPayload extends RemoteEventPayload {
	repo_path: string;
	payload: { entry: ProgressEntry; acpSessionId?: string };
}

export interface ProjectProgressState {
	entries: ProgressEntry[];
	nextCursor: number | null;
	ptyIds: string[];
	/// The divider position, frozen when the dialog opened. The stored value
	/// moves on close; redrawing the line under the reader's cursor while they
	/// are still reading is the one thing it must not do.
	dividerMs?: number;
	loading: boolean;
	error: string | null;
}

const [dialogVisible, setDialogVisible] = createSignal(false);
const [requestedProject, setRequestedProject] = createSignal<string | null>(null);
const [selectedPtyId, setSelectedPtyId] = createSignal<string | null>(null);
const [blockedOnly, setBlockedOnly] = createSignal(false);
/** Bumped on every live entry, from any project (the cross-project view re-reads). */
const [liveRevision, setLiveRevision] = createSignal(0);
/** Show the host trace (intent, delegated, message) in the list. Off by default. */
const [showActivity, setShowActivity] = createSignal(false);
const [view, setView] = createSignal<ProgressView>("list");

function messageOf(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/** A set of ids kept in this browser and shared between its windows. */
function createStoredIds(key: string) {
	function stored(): Set<string> | undefined {
		try {
			const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
			return new Set(Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : []);
		} catch {
			return undefined;
		}
	}
	const [ids, setIds] = createSignal(stored() ?? new Set<string>());
	return {
		has: (id: string) => ids().has(id),
		reload: () => setIds(stored() ?? ids()),
		onStorage: (event: StorageEvent) => {
			if (event.key === key || event.key === null) setIds(stored() ?? new Set<string>());
		},
		set(changed: string[], present: boolean): void {
			// Merge other windows' changes before applying this delta.
			const next = new Set(stored() ?? ids());
			for (const id of changed) {
				if (present) next.add(id);
				else next.delete(id);
			}
			setIds(next);
			try {
				localStorage.setItem(key, JSON.stringify([...next]));
			} catch {
				// Storage unavailable: keep the current page functional.
			}
		},
	};
}

export function createProgressStore() {
	// Client-session presentation only: never saved with collection settings or the journal.
	const [popupsMuted, setPopupsMuted] = createSignal(false);
	function mutePopups(): void {
		setPopupsMuted(true);
		toastsStore.removeGroup("progress-done");
	}
	const [state, setState] = createStore<{
		projects: Record<string, ProjectProgressState>;
		flows: Record<string, ProjectFlowState>;
	}>({ projects: {}, flows: {} });
	// Entries that arrived while the dialog was closed. The bell shows this
	// count. It is deliberately NOT a query across every registered repository:
	// that fan-out is what made the old panel fire 78 requests on open, and it
	// answered with one red block per repository that no longer existed.
	const [arrivedSinceOpen, setArrivedSinceOpen] = createSignal(0);
	const visitedScopes = new Set<string | null>();
	// A refresh/selection change invalidates older-page responses, even for A → B → A.
	let listEpoch = 0;
	// An Inbox row owns its recorded backend, even if repo placement changes.
	let requestedOrigin: string | null | undefined;
	let requestedEntryId: number | undefined;
	// The rich sidebar's own copy of each project's flow. Kept apart from
	// `flows` because the dialog scopes that one to a terminal and guards it
	// against the dialog's selection; the sidebar always wants the whole project.
	const [sidebarFlows, setSidebarFlows] = createStore<Record<string, ProgressFlow>>({});
	const sidebarFlowFetchedAt = new Map<string, number>();
	const SIDEBAR_FLOW_MIN_GAP_MS = 5000;
	// An ask inside the gap is not dropped: one trailing refresh runs when the gap ends.
	const sidebarFlowTrailing = new Map<string, ReturnType<typeof setTimeout>>();
	// Responses are applied only if no reset and no newer request happened since they were sent.
	let sidebarFlowEpoch = 0;
	const sidebarFlowSeq = new Map<string, number>();
	const sidebarFlowApplied = new Map<string, number>();
	// Rows showing the flow of a project; the trailing refresh is cancelled when the last one leaves.
	const sidebarFlowHolds = new Map<string, number>();

	// Inbox receipts are independent of project-view dividers and terminal lifetime.
	// Use the journal identity AND backend origin: ids are only unique on one daemon.
	const inboxReads = createStoredIds("tuic.inbox.read.v1");
	// Rows the user removed from the Inbox. The journal keeps them.
	const inboxCleared = createStoredIds("tuic.inbox.cleared.v1");
	const [inboxEntries, setInboxEntries] = createSignal<ProgressEntry[]>([]);
	const [inboxRevision, setInboxRevision] = createSignal(0);
	const [inboxLoading, setInboxLoading] = createSignal(true);
	const [inboxFailed, setInboxFailed] = createSignal(false);
	const [inboxLiveFailed, setInboxLiveFailed] = createSignal(false);
	const inboxId = (entry: ProgressEntry): string =>
		`progress:${JSON.stringify([entry.originConnectionId ?? null, entry.project, entry.id, entry.createdAtMs])}`;
	let inboxHolders = 0;
	let inboxEpoch = 0;
	let stopInbox: (() => void) | undefined;
	function retainInbox(): () => void {
		if (++inboxHolders === 1) {
			inboxReads.reload();
			inboxCleared.reload();
			setInboxLiveFailed(false);
			const epoch = ++inboxEpoch;
			let running = false;
			let dirty = false;
			const retry = createRetry(() => void refresh());
			async function refresh(): Promise<void> {
				if (epoch !== inboxEpoch) return;
				if (running) {
					dirty = true;
					return;
				}
				running = true;
				setInboxLoading(true);
				do {
					dirty = false;
					let failed = false;
					let localFailed = false;
					const scopes: (string | null)[] = [
						null,
						...Object.values(remoteConnectionsStore.getConnections())
							.filter((c) => c.status === "connected")
							.map((c) => c.connection.id),
					];
					const results = await Promise.all(
						scopes.map(async (connectionId) => {
							try {
								// Read the actual journal, not registered repositories (which may no longer exist).
								const entries: ProgressEntry[] = [];
								let cursor: number | undefined;
								for (;;) {
									const page = await invoke<ProgressEntry[]>(
										"progress_recent",
										{ input: { inbox: true, cursor } },
										connectionId,
									);
									if (epoch !== inboxEpoch) return [];
									const next = page.at(-1)?.id;
									if (next === undefined) break;
									entries.push(...page.map((entry) => ({ ...entry, originConnectionId: connectionId })));
									if (cursor !== undefined && next >= cursor) throw new Error("Progress pagination did not advance");
									cursor = next;
								}
								return entries;
							} catch {
								failed = true;
								if (connectionId === null) localFailed = true;
								return inboxEntries().filter((entry) => (entry.originConnectionId ?? null) === connectionId);
							}
						}),
					);
					if (epoch !== inboxEpoch) return;
					// Offline scopes remain visible, rather than silently resolving unread outcomes.
					const offline = inboxEntries().filter((entry) => !scopes.includes(entry.originConnectionId ?? null));
					setInboxEntries([...results.flat(), ...offline].sort((a, b) => b.createdAtMs - a.createdAtMs || b.id - a.id));
					setInboxFailed(failed);
					// A remote is read again when its connection changes; its failure must not repeat every scope.
					if (localFailed) retry.failed();
					else retry.stop();
				} while (dirty && epoch === inboxEpoch);
				running = false;
				if (epoch === inboxEpoch) setInboxLoading(false);
			}
			const dispose = createRoot((dispose) => {
				createEffect(
					on(
						() => [
							inboxRevision(),
							Object.values(remoteConnectionsStore.getConnections())
								.map((c) => `${c.connection.id}:${c.status}`)
								.join("|"),
						],
						() => void refresh(),
						{ defer: true },
					),
				);
				return dispose;
			});
			let unsubscribe: (() => void) | undefined;
			function recorded(payload: ProgressRecordedPayload) {
				if (epoch !== inboxEpoch) return;
				const origin = remoteEventOrigin(payload);
				if (payload.__tuic_origin !== undefined && !origin) return;
				const entry = payload.payload.entry;
				if (entry.type !== "done" && entry.type !== "answer" && !(entry.type === "message" && !entry.targetPtyId))
					return;
				if (running) {
					dirty = true;
					return;
				}
				const row = { ...entry, originConnectionId: origin?.connection ?? null };
				setInboxEntries((current) => [row, ...current.filter((item) => inboxId(item) !== inboxId(row))]);
			}
			void subscribeEvents(
				{ "progress-recorded": (payload) => recorded(payload as ProgressRecordedPayload) },
				{ onResync: () => void refresh() },
			)
				.then((stop) => {
					if (epoch !== inboxEpoch) stop();
					else unsubscribe = stop;
				})
				.catch(() => {
					if (epoch === inboxEpoch) setInboxLiveFailed(true);
				})
				.finally(() => void refresh());
			const storage = (event: StorageEvent) => {
				inboxReads.onStorage(event);
				inboxCleared.onStorage(event);
			};
			window.addEventListener("storage", storage);
			stopInbox = () => {
				retry.stop();
				dispose();
				unsubscribe?.();
				window.removeEventListener("storage", storage);
			};
		}
		let released = false;
		return () => {
			if (released) return;
			released = true;
			if (--inboxHolders === 0) {
				inboxEpoch++;
				stopInbox?.();
				stopInbox = undefined;
			}
		};
	}

	function ensure(project: string): void {
		if (state.projects[project]) return;
		setState("projects", project, { entries: [], nextCursor: null, ptyIds: [], loading: false, error: null });
	}

	async function readProject(project: string, older: boolean, freezeDivider = true): Promise<void> {
		// A previous project's deletion may finish after selection moved elsewhere.
		if (requestedProject() !== project) return;
		ensure(project);
		const current = state.projects[project];
		if (older && (current.loading || current.nextCursor == null)) return;
		const cursor = older ? current.nextCursor : requestedEntryId === undefined ? null : requestedEntryId + 1;
		const epoch = older ? listEpoch : ++listEpoch;
		const ptyId = selectedPtyId();
		const blocked = blockedOnly();
		const activity = showActivity();
		const isCurrent = () =>
			epoch === listEpoch &&
			requestedProject() === project &&
			selectedPtyId() === ptyId &&
			blockedOnly() === blocked &&
			showActivity() === activity;
		setState("projects", project, { loading: true, error: null, ...(!older ? { nextCursor: null } : {}) });
		try {
			const originConnectionId =
				requestedOrigin === undefined ? (owningConnectionFor("progress_list", { project }) ?? null) : requestedOrigin;
			const page = await invoke<ProgressList>(
				"progress_list",
				{
					project,
					input: {
						includeActivity: activity,
						blockedOnly: blocked,
						...(ptyId ? { ptyId } : {}),
						limit: 100,
						...(cursor != null ? { cursor } : {}),
					},
				},
				originConnectionId,
			);
			if (!isCurrent()) return;
			page.entries = page.entries.map((entry) => ({ ...entry, originConnectionId }));
			const frozen = freezeDivider ? (state.projects[project]?.dividerMs ?? page.lastViewedMs) : page.lastViewedMs;
			setState("projects", project, {
				loading: false,
				error: null,
				dividerMs: frozen,
				nextCursor: page.nextCursor ?? null,
			});
			setState("projects", project, "entries", reconcile(older ? [...current.entries, ...page.entries] : page.entries));
			setState("projects", project, "ptyIds", reconcile(page.ptyIds ?? []));
		} catch (error) {
			if (!isCurrent()) return;
			setState("projects", project, { loading: false, error: messageOf(error) });
		}
	}

	function refreshProject(project: string, freezeDivider = true): Promise<void> {
		return readProject(project, false, freezeDivider);
	}

	function loadOlder(): Promise<void> {
		const project = requestedProject();
		return project ? readProject(project, true) : Promise.resolve();
	}

	/// The Flow view's read. The backend builds the whole sequence — columns,
	/// order, arrows, redaction — so this only stores what came back.
	async function refreshFlow(project: string): Promise<void> {
		const ptyId = selectedPtyId();
		const origin = requestedOrigin;
		setState("flows", project, (current) => ({ ...(current ?? {}), loading: true, error: null }));
		try {
			const flow = await invoke<ProgressFlow>(
				"progress_flow",
				{
					project,
					input: ptyId ? { ptyId } : {},
				},
				origin,
			);
			if (requestedProject() !== project || selectedPtyId() !== ptyId || requestedOrigin !== origin) return;
			setState("flows", project, { data: flow, loading: false, error: null });
		} catch (error) {
			if (requestedProject() !== project || selectedPtyId() !== ptyId || requestedOrigin !== origin) return;
			setState("flows", project, { loading: false, error: messageOf(error) });
		}
	}

	/// Reads the existing `progress_flow` command for the rich sidebar's subagent
	/// lines. Rows of one repo ask together, so asks closer than the gap collapse
	/// into one trailing refresh.
	async function refreshSidebarFlow(project: string): Promise<void> {
		const elapsed = Date.now() - (sidebarFlowFetchedAt.get(project) ?? 0);
		// A last read stamped in the future means the clock went back: read now. Waiting
		// out the skew could exceed setTimeout's 2^31-1 ms limit, which fires after 1 ms
		// and re-arms the trailing timer in a busy loop.
		const wait = elapsed < 0 ? 0 : SIDEBAR_FLOW_MIN_GAP_MS - elapsed;
		if (wait > 0) {
			if (!sidebarFlowTrailing.has(project)) {
				sidebarFlowTrailing.set(
					project,
					setTimeout(() => {
						sidebarFlowTrailing.delete(project);
						void refreshSidebarFlow(project);
					}, wait),
				);
			}
			return;
		}
		sidebarFlowFetchedAt.set(project, Date.now());
		const epoch = sidebarFlowEpoch;
		const seq = (sidebarFlowSeq.get(project) ?? 0) + 1;
		sidebarFlowSeq.set(project, seq);
		try {
			const flow = await invoke<ProgressFlow>("progress_flow", { project, input: {} });
			// Drop only a response older than one already applied: a newer read that failed
			// must not discard an older valid one.
			if (epoch !== sidebarFlowEpoch || seq < (sidebarFlowApplied.get(project) ?? 0)) return;
			sidebarFlowApplied.set(project, seq);
			setSidebarFlows(project, reconcile(flow));
		} catch (error) {
			if (epoch !== sidebarFlowEpoch || seq < (sidebarFlowApplied.get(project) ?? 0)) return;
			// Keep the last flow: a failed read must not blank the subagent lines.
			toastsStore.add("Progress Flow unavailable", messageOf(error), "warn", false);
		}
	}

	/// Registers a row that shows `project`'s flow. The returned release cancels the
	/// pending trailing refresh once no row is left.
	function holdSidebarFlow(project: string): () => void {
		sidebarFlowHolds.set(project, (sidebarFlowHolds.get(project) ?? 0) + 1);
		let released = false;
		return () => {
			if (released) return;
			released = true;
			const left = (sidebarFlowHolds.get(project) ?? 1) - 1;
			if (left > 0) {
				sidebarFlowHolds.set(project, left);
				return;
			}
			sidebarFlowHolds.delete(project);
			clearTimeout(sidebarFlowTrailing.get(project));
			sidebarFlowTrailing.delete(project);
		};
	}

	/// Refresh whichever view is showing. The list stays the source of the
	/// divider and of deletion, so it is read in both.
	function refreshVisible(project: string, freezeDivider = true): void {
		void refreshProject(project, freezeDivider);
		if (view() === "flow") void refreshFlow(project);
	}

	function open(
		project: string | null = null,
		ptyId?: string | null,
		originConnectionId?: string | null,
		entryId?: number,
	): void {
		requestedOrigin = originConnectionId;
		requestedEntryId = entryId;
		const target = project ?? repositoriesStore.state.activeRepoPath ?? null;
		const activeId = terminalsStore.state.activeId;
		const active = activeId ? terminalsStore.state.terminals[activeId] : undefined;
		const selected = ptyId === undefined ? (active?.repoPath === target ? active.sessionId : null) : ptyId;
		visitedScopes.clear();
		visitedScopes.add(selected ?? null);
		setRequestedProject(target);
		setSelectedPtyId(selected ?? null);
		setArrivedSinceOpen(0);
		setDialogVisible(true);
		if (target) {
			// A project opened for the first time in this session has no frozen
			// divider yet, so the stored one is adopted here and held until close.
			setState("projects", target, (current) => ({
				...(current ?? { entries: [], nextCursor: null, ptyIds: [], loading: false, error: null }),
			}));
			setState("projects", target, "entries", []);
			refreshVisible(target, false);
		}
	}

	function selectPty(ptyId: string | null): void {
		requestedEntryId = undefined;
		visitedScopes.add(ptyId);
		setSelectedPtyId(ptyId);
		const project = requestedProject();
		if (project) {
			setState("projects", project, "entries", []);
			setState("projects", project, "dividerMs", undefined);
			refreshVisible(project, false);
		}
	}

	async function close(): Promise<void> {
		const project = requestedProject();
		const origin = requestedOrigin;
		setDialogVisible(false);
		listEpoch++;
		if (!project) return;
		let failure: unknown;
		for (const ptyId of visitedScopes) {
			try {
				await invoke("progress_mark_viewed", { project, ...(ptyId ? { ptyId } : {}) }, origin);
			} catch (error) {
				failure ??= error;
			}
		}
		setState("projects", project, "dividerMs", undefined);
		if (failure !== undefined) {
			// Failing to move the divider costs the reader a stale line, never an
			// entry. It is not worth a toast.
			setState("projects", project, "error", messageOf(failure));
		}
	}

	async function deleteEntries(project: string, ids: number[]): Promise<boolean> {
		ensure(project);
		setState("projects", project, "error", null);
		try {
			await invoke(
				"progress_delete",
				{ project, input: { ids } },
				requestedProject() === project ? requestedOrigin : undefined,
			);
			setLiveRevision((n) => n + 1);
			setInboxRevision((n) => n + 1);
			await refreshProject(project);
			return true;
		} catch (error) {
			setState("projects", project, "error", messageOf(error));
			return false;
		}
	}

	/// A scoped Flow also draws the terminal's parent and children, so an
	/// entry from or to any of its columns is on screen.
	function drawnInFlow(project: string, entry: ProgressEntry): boolean {
		if (view() !== "flow") return false;
		const participants = state.flows[project]?.data?.participants ?? [];
		return participants.some((p) => p.id === entry.ptyId || p.id === entry.targetPtyId);
	}

	function presentLive(payload: ProgressRecordedPayload): void {
		const origin = remoteEventOrigin(payload);
		if (payload.__tuic_origin !== undefined && !origin) return;
		const entry = { ...payload.payload.entry, originConnectionId: origin?.connection ?? null };
		setLiveRevision((n) => n + 1);
		const project = payload.repo_path;
		const showing = dialogVisible() && requestedProject() === project;
		let onScreen = true;
		if (showing && (selectedPtyId() === null || selectedPtyId() === entry.ptyId)) {
			refreshVisible(project);
		} else if (showing && drawnInFlow(project, entry)) {
			void refreshFlow(project);
		} else {
			onScreen = false;
		}
		// An `intent:` is what the agent set out to do, and a hand-off is one
		// agent talking to another — neither is an outcome. They belong in the
		// journal and not in the user's face: no toast, and no bell count.
		// A question is the user's own: no toast. Its answer is an outcome.
		if (entry.type !== "done" && entry.type !== "blocked" && entry.type !== "answer") return;
		if (!onScreen) setArrivedSinceOpen((count) => count + 1);
		const projectName =
			repositoriesStore.get(payload.repo_path)?.displayName ??
			payload.repo_path.split(/[\\/]/).pop() ??
			payload.repo_path;
		if (
			(entry.type !== "blocked" || (payload.payload.acpSessionId && !entry.question)) &&
			!notificationsStore.isSessionSilenced(entry.ptyId)
		) {
			void showNativeNotice({
				title: `${projectName} · Progress ${entry.type}`,
				body: entry.text,
				key: `progress:${payload.repo_path}:${entry.type}:${entry.text}`,
				target: { kind: "progress", project: payload.repo_path, ptyId: entry.ptyId ?? null },
				isCurrent: () => !notificationsStore.isSessionSilenced(entry.ptyId),
			});
		}
		// Blocked means the agent is waiting on the user. Keep its warning card
		// even when routine completion popups are muted; collection and native
		// notification preferences remain independent of this transient-card control.
		if (popupsMuted() && entry.type !== "blocked") return;
		toastsStore.add(
			// The repo badge already names the project (it is passed below), so a
			// title of "<project> · <step>" printed it twice and spent half the
			// title's width doing it. The project name is the title only when
			// there is no step to put there.
			entry.step ?? projectName,
			entry.text,
			entry.type === "blocked" ? "warn" : "info",
			// Silent by default: a blocked entry is not automatically a request
			// for the user's attention.
			false,
			{ label: "Open Progress", onClick: () => open(payload.repo_path, entry.ptyId ?? null) },
			entry.question?.kind === "yes_no" ? 0 : undefined,
			payload.repo_path,
			entry.ptyId,
			false,
			{
				progress: entry,
				...(entry.type !== "blocked"
					? { dismissGroup: "progress-done", secondaryAction: { label: "Mute", onClick: mutePopups } }
					: {}),
			},
		);
	}

	return {
		inboxEntries,
		refreshInbox: () => setInboxRevision((n) => n + 1),
		inboxLoading,
		inboxFailed: () => inboxFailed() || inboxLiveFailed(),
		inboxId,
		inboxIsRead: inboxReads.has,
		setInboxReadsFor: inboxReads.set,
		inboxUnread: (entry: ProgressEntry) => !inboxReads.has(inboxId(entry)),
		setInboxRead: (id: string, read: boolean) => inboxReads.set([id], read),
		inboxIsCleared: inboxCleared.has,
		clearInbox: (ids: string[]) => inboxCleared.set(ids, true),
		retainInbox,
		popupsMuted,
		mutePopups,
		unmutePopups: () => setPopupsMuted(false),
		state,
		dialogVisible,
		requestedProject,
		selectedPtyId,
		selectPty,
		liveRevision,
		showActivity,
		setShowActivity: (value: boolean) => {
			if (value === showActivity()) return;
			setShowActivity(value);
			const project = requestedProject();
			if (project) {
				setState("projects", project, "entries", []);
				void refreshProject(project);
			}
		},
		blockedOnly,
		setBlockedOnly: (value: boolean) => {
			setBlockedOnly(value);
			const project = requestedProject();
			if (project) {
				setState("projects", project, "entries", []);
				void refreshProject(project);
			}
		},
		view,
		setView: (next: ProgressView) => {
			setView(next);
			const project = requestedProject();
			if (next === "flow" && project) void refreshFlow(project);
		},
		refreshFlow,
		sidebarFlow: (project: string): ProgressFlow | undefined => sidebarFlows[project],
		refreshSidebarFlow,
		holdSidebarFlow,
		fetchFlowDetail: (detail: FlowDetailRef) =>
			invoke<{ text: string }>("progress_flow_detail", { input: detail }).then((result) => result.text),
		open,
		/** Open the selected historical result, not merely the newest page for its agent. */
		openEntry: (entry: ProgressEntry) => {
			setBlockedOnly(false);
			setShowActivity(entry.type === "message");
			setView("list");
			open(entry.project, entry.ptyId ?? null, entry.originConnectionId, entry.id);
		},
		close,
		toggle: () => (dialogVisible() ? void close() : open()),
		refreshProject,
		loadOlder,
		deleteEntries,
		presentLive,
		/** Acknowledge the bell count without changing journal entries or view dividers. */
		markRead: () => setArrivedSinceOpen(0),
		get unreadCount() {
			return arrivedSinceOpen();
		},
		resetForTests() {
			listEpoch++;
			requestedOrigin = undefined;
			requestedEntryId = undefined;
			batch(() => {
				setState("projects", reconcile({}));
				setState("flows", reconcile({}));
				setSidebarFlows(reconcile({}));
				sidebarFlowFetchedAt.clear();
				sidebarFlowEpoch++;
				sidebarFlowSeq.clear();
				sidebarFlowApplied.clear();
				sidebarFlowHolds.clear();
				for (const timer of sidebarFlowTrailing.values()) clearTimeout(timer);
				sidebarFlowTrailing.clear();
				setView("list");
				setDialogVisible(false);
				setRequestedProject(null);
				setSelectedPtyId(null);
				setBlockedOnly(false);
				setShowActivity(false);
				setArrivedSinceOpen(0);
				setPopupsMuted(false);
				visitedScopes.clear();
			});
		},
	};
}

export const progressStore = createProgressStore();
