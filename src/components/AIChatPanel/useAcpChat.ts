import type { AcpAnswerSource } from "../../types/acp";
import type { MessageAction, MessageReactions } from "../../types/messageActions";
/**
 * One ego for the whole app, with one ACP session per open chat tab.
 *
 * The chat is global (Boss, 2026-09-28): the same tabs and the same
 * conversation whichever repository is on screen, and every session is rooted
 * at the workspace (`~/Gits`) rather than at one repository. The repository
 * being viewed travels with each prompt as a context hint, never as the scope.
 *
 * Opening the panel connects ego and restores the selected conversation.
 * Switching repository starts no process and loads no session: the
 * per-repository binding this replaced did both, and a webview reload that
 * lost it launched a fresh ego for every repository visited — 26 at once.
 *
 * The panel binds to a session, never to a terminal. A turn ego runs outlives
 * any tab, may touch files no tab is showing, and two windows are looking at
 * the same conversation.
 */

import { createEffect, createSignal, onCleanup, untrack } from "solid-js";
import { invoke } from "../../invoke";
import { type AcpListedSession, acpClient, type ChatLaunch, type ChatOpenRequest } from "../../services/acpClient";
import { createAiChatSelectionSync } from "../../services/aiChatSelection";
import { stopChatVoice } from "../../services/chatVoice";
import { acpStore } from "../../stores/acp";
import { type AcpTranscriptEntry, acpTranscript } from "../../stores/acpTranscript";
import { aiChatTabs } from "../../stores/aiChatTabs";
import { appLogger } from "../../stores/appLogger";
import { settingsStore } from "../../stores/settings";
import { toastsStore } from "../../stores/toasts";
import { subscribeEvents } from "../../transport";
import type {
	AcpAttachmentSnapshot,
	AcpClientError,
	AcpConnectionId,
	AcpConnectionSnapshot,
	AcpContentBlock,
	AcpElicitationAction,
	AcpHostRequestId,
	AcpPendingInteraction,
	AcpSessionConfigOption,
	AcpSessionConfigOptionValue,
	AcpSessionId,
	AcpTerminal,
} from "../../types/acp";
import { randomUuid } from "../../utils/randomId";
import { updateAppConfig } from "../../utils/updateAppConfig";
import { createRetryCountdown } from "./retryCountdown";

/** The one connection this app uses and the tab it last showed. Module scope,
 *  so a panel that unmounts and comes back finds it rather than starting another. */
type Binding = { connectionId: AcpConnectionId; sessionId: AcpSessionId | null; root: string; launch?: ChatLaunch };
let binding: Binding | null = null;
let defaultBinding: Binding | null = null;
const [freshStarts, setFreshStarts] = createSignal<Record<string, { source: string; at: number; count: number }>>({});
const [launches, setLaunches] = createSignal<Record<string, ChatLaunch>>({});

/** The start in flight, so a second send while ego launches waits for it. */
let starting: Promise<Started | null> | null = null;
let connectingDefault: Promise<Binding> | null = null;

/** Where every chat runs, asked of the backend once. */
let workspaceRoot: Promise<string> | null = null;

/** Tabs are one list for the app, not one per repository. */
const TABS = "global";
const PROMPT_CONFIRMATION_TIMEOUT_MS = 30_000;

/** `session/load` calls in flight, keyed by connection and session. Each load
 *  makes ego admit every MCP server again, so one tab gets one load at a time. */
const replaying = new Map<string, Promise<boolean>>();

/** Loads that failed. Only an explicit action retries them: a reactive re-run
 *  that retried would turn one refusal into a storm of MCP initializes. */
const refused = new Map<string, unknown>();

/** What a start produced: the session to use, and whether it was just created. */
interface Started {
	connectionId: AcpConnectionId;
	sessionId: AcpSessionId;
	fresh: boolean;
}

/** Tests only: forget the connection and everything resolved for it. */
export function resetAcpChatBindings(): void {
	binding = null;
	defaultBinding = null;
	setLaunches({});
	setFreshStarts({});
	starting = null;
	connectingDefault = null;
	workspaceRoot = null;
	replaying.clear();
	refused.clear();
}

/** The root every chat session runs in, as the backend resolves it from the
 *  `ai_chat_workspace` setting. */
function chatRoot(): Promise<string> {
	workspaceRoot ??= invoke<string>("acp_workspace_root").catch((failure: unknown) => {
		workspaceRoot = null;
		throw failure;
	});
	return workspaceRoot;
}

/** `ready` is configured but disconnected: retained history stays readable,
 *  and reopening the panel or sending a message attaches it again. */
export type AcpChatPhase = "unconfigured" | "ready" | "starting" | "failed" | "live";

/** The client surface this hook drives, named so a test can hand it another. */
export type AcpChatClient = Pick<
	typeof acpClient,
	| "openConversation"
	| "connect"
	| "reconnect"
	| "disconnect"
	| "newSession"
	| "loadSession"
	| "closeSession"
	| "deleteSession"
	| "listSessions"
	| "prompt"
	| "cancel"
	| "answerPermission"
	| "cancelPermission"
	| "answerElicitation"
	| "setConfigOption"
	| "pause"
	| "resumeTurn"
	| "compact"
	| "forkSession"
>;

/**
 * The host's structured refusal behind a failure, whichever transport carried
 * it: IPC rejects with the object, HTTP with an Error whose message holds the
 * JSON body. Null for anything the host did not answer (a lost reply, a network error).
 */
function hostRefusal(failure: unknown): AcpClientError | null {
	let error = failure;
	if (error instanceof Error || typeof error === "string") {
		const message = error instanceof Error ? error.message : error;
		const start = message.indexOf("{");
		if (start < 0) return null;
		try {
			error = JSON.parse(message.slice(start));
		} catch {
			return null;
		}
	}
	if (!error || typeof error !== "object") return null;
	const refusal = error as Partial<AcpClientError>;
	return typeof refusal.code === "string" && typeof refusal.message === "string" ? (refusal as AcpClientError) : null;
}

/** A refusal, as a person reads it. Rust answers with an `AcpClientError`. */
function describe(error: unknown): string {
	const refusal = hostRefusal(error);
	if (refusal) return refusal.message;
	if (typeof error === "string") return error;
	if (error && typeof error === "object" && "message" in error) {
		return String((error as Partial<AcpClientError>).message);
	}
	return String(error);
}

/** ACP's resource-not-found code: ego answers it for a session it does not have, with `data.sessionId`. */
const RESOURCE_NOT_FOUND = -32002;

/**
 * A session/load refusal for a session ego does not have. The host preserves it as
 * agent_error, not not_found; the agent's code and `data.sessionId` say which, never the text.
 */
function missingSavedSession(failure: unknown, session: AcpSessionId): boolean {
	const refusal = hostRefusal(failure);
	if (refusal?.code !== "agent_error" || refusal.operation !== "load" || refusal.agentCode !== RESOURCE_NOT_FOUND)
		return false;
	// A deleted session carries no id; a named one must be this session.
	const named = (refusal.agentData as { sessionId?: unknown } | null | undefined)?.sessionId;
	return named === undefined || named === session;
}

/** ego's prompt refusal for an exhausted context window: `data.kind` `context_overflow`. */
export function createAcpChat(
	viewedRepo: () => string | null,
	active: () => boolean,
	client: AcpChatClient & Partial<Pick<typeof acpClient, "cancelToolCall" | "retryProvider">> = acpClient,
) {
	const [connectionId, setConnectionId] = createSignal<AcpConnectionId | null>(null);
	const [sessionId, setSessionId] = createSignal<AcpSessionId | null>(null);
	const retryStatus = () => {
		const session = sessionId();
		return session ? acpTranscript.retry(session) : null;
	};
	const retry = createRetryCountdown(retryStatus);
	const [requestedRetry, setRequestedRetry] = createSignal<ReturnType<typeof retryStatus>>(null);
	const [retryPending, setRetryPending] = createSignal(false);
	const [root, setRoot] = createSignal<string | null>(null);
	const [connecting, setConnecting] = createSignal(false);
	const [error, setError] = createSignal<string | null>(null);
	const [listedSessions, setListedSessions] = createSignal<AcpListedSession[]>([]);
	let catalogueRequest = 0;
	let selection = 0;
	let linkedSelection: AcpSessionId | null = null;
	let selecting: { session: AcpSessionId; promise: Promise<void> } | null = null;
	let failedSession: AcpSessionId | null = null;
	type PromptSubmission = {
		id: AcpConnectionId;
		session: AcpSessionId;
		text: string;
		images: Extract<AcpContentBlock, { type: "image" }>[];
		files: { name: string; path: string }[];
		repo: string | null;
		/** One submission's key: an explicit retry resends it so ego answers the same `messageId`. */
		idempotencyKey: string;
		steerTurnId?: string;
	};
	// Presentation receipts are not an actor queue. Dismissing one never changes the agent request.
	type SendingPrompt = Omit<PromptSubmission, "id" | "session"> & {
		localId: number;
		id: AcpConnectionId | null;
		session: AcpSessionId | null;
		dispatch?: symbol;
		priorUsers?: ReadonlySet<string>;
		messageId?: string;
		unconfirmed?: boolean;
		correction: boolean;
		acceptedDuringTurn?: boolean;
		failed: boolean;
		failure?: string;
	};
	let nextSendingId = 0;
	const [sending, setSending] = createSignal<SendingPrompt[]>([]);
	const confirmationTimers = new Map<symbol, ReturnType<typeof setTimeout>>();
	const dispatches = new Map<number, Promise<string>>();
	onCleanup(() => {
		for (const timer of confirmationTimers.values()) clearTimeout(timer);
		confirmationTimers.clear();
	});

	/** A successor replaces the source tab, so its local receipts must follow too.
	 * Detach from the source connection so a late result cannot acknowledge a successor send. */
	function addSessionTab(session: AcpSessionId, replacing?: AcpSessionId | null, replaceAll = false): void {
		// A new conversation created without a selection adopts sessionless receipts.
		const source = replacing;
		if (source !== undefined && source !== session) {
			setSending((pending) =>
				pending.map((prompt) =>
					prompt.session === source && !prompt.messageId ? { ...prompt, session, id: null } : prompt,
				),
			);
		}
		if (replaceAll) aiChatTabs.replace(TABS, session);
		else aiChatTabs.add(TABS, session, replacing ?? undefined);
	}

	const [messageReactions, setMessageReactions] = createSignal<Record<string, MessageReactions>>({});
	let marksRevision = 0;
	let marksDisposed = false;
	const refreshMarks = async () => {
		const session = sessionId();
		if (!session) return;
		const revision = ++marksRevision;
		try {
			const marks = await invoke<MessageReactions>("acp_message_reactions", { sessionId: session });
			if (!marksDisposed && revision === marksRevision)
				setMessageReactions((current) => ({ ...current, [session]: marks ?? {} }));
		} catch (failure) {
			appLogger.debug("ai-chat", "message marks unavailable", failure);
		}
	};
	createEffect(() => {
		sessionId();
		void refreshMarks();
	});
	const marksSubscription = subscribeEvents(
		{ "settings-changed": () => void refreshMarks() },
		{ onResync: () => void refreshMarks() },
	);
	onCleanup(() => {
		marksDisposed = true;
		marksSubscription.then((stop) => stop()).catch(() => {});
	});

	const [compactingSource, setCompactingSource] = createSignal<{ id: AcpConnectionId; session: AcpSessionId } | null>(
		null,
	);
	let compaction: Promise<boolean> | null = null;

	aiChatTabs.refresh();
	async function readLaunches(): Promise<boolean> {
		const config = await invoke<{ ai_chat_launches?: Record<string, ChatLaunch>; ai_chat_master_prompt?: string }>(
			"load_config",
		);
		setLaunches(config?.ai_chat_launches ?? {});
		return Boolean(config?.ai_chat_master_prompt);
	}
	void readLaunches().catch((failure: unknown) =>
		appLogger.error("ai-chat", "reading conversation launches failed", failure),
	);

	async function openCustom(request: ChatOpenRequest, isCurrent = () => true, publish = true): Promise<boolean> {
		const attempt = client.openConversation(request);
		// A superseded open still resolves: ego has already created and persisted its conversation.
		const opened =
			(await guard("opening configured conversation", () => attempt, isCurrent)) ?? (await attempt.catch(() => null));
		if (!opened) return false;
		setLaunches((current) => ({ ...current, [opened.sessionId]: opened.launch }));
		if (!isCurrent()) {
			// A superseded new conversation still owns a tab; it must not take the focus.
			if (!request.sessionId) aiChatTabs.append(TABS, opened.sessionId);
			return false;
		}
		binding = {
			connectionId: opened.connection.connectionId,
			sessionId: opened.sessionId,
			root: opened.launch.workspace,
			launch: opened.launch,
		};
		addSessionTab(opened.sessionId, !request.sessionId && !aiChatTabs.active(TABS) ? null : undefined);
		setRoot(opened.launch.workspace);
		setConnectionId(binding.connectionId);
		setSessionId(opened.sessionId);
		if (publish) await guard("saving conversation", () => remember(opened.sessionId), isCurrent);
		return true;
	}

	async function remember(session: AcpSessionId, replacing?: AcpSessionId): Promise<void> {
		await sharedSelection.select(session, replacing);
	}

	/** Listing is optional discovery, never evidence that the selected session
	 * failed to attach. A slow or broken catalogue must not hold the composer. */
	async function refreshSessions(id: AcpConnectionId, target: string): Promise<void> {
		const request = ++catalogueRequest;
		const isCurrent = () => request === catalogueRequest && connectionId() === id;
		try {
			const rows: AcpListedSession[] = [];
			let cursor: string | undefined;
			do {
				const page = await client.listSessions(id, target, cursor);
				if (!isCurrent()) return;
				rows.push(...page.sessions.filter((session) => session.cwd === target));
				cursor = page.nextCursor || undefined;
			} while (cursor);
			setListedSessions(rows);
		} catch (failure) {
			appLogger.warn("ai-chat", "listing conversations failed", failure);
		}
	}

	/** Share the default connection even when several tab selections start it. */
	function connectDefault(target: string): Promise<Binding> {
		if (defaultBinding && acpStore.connection(defaultBinding.connectionId)?.state === "ready")
			return Promise.resolve(defaultBinding);
		defaultBinding = null;
		connectingDefault ??= (async () => {
			const snapshot = await client.connect(target);
			defaultBinding = { connectionId: snapshot.connectionId, sessionId: null, root: target };
			return defaultBinding;
		})().finally(() => {
			connectingDefault = null;
		});
		return connectingDefault;
	}

	/** Selecting a saved tab requests attachment before the first message.
	 *  Remounts preserve refused loads; explicit selections may retry them.
	 *  Only the latest selection may change the visible tab. */
	async function selectSession(
		session: AcpSessionId,
		explicit = true,
		publish = true,
		replacing?: AcpSessionId,
	): Promise<void> {
		if (sessionId() && sessionId() !== session) await stopChatVoice(sessionId());
		if (publish) {
			if (linkedSelection !== session) linkedSelection = null;
			await sharedSelection.ready;
			sharedSelection.invalidate();
		}
		// Automatic open, Send and a tab click share the same attachment request.
		// Returning it also makes callers wait for its success or refusal.
		if (selecting?.session === session && session === sessionId()) return selecting.promise;
		const promise = attachSelected(session, explicit, publish, replacing).finally(() => {
			if (selecting?.promise === promise) selecting = null;
		});
		selecting = { session, promise };
		return promise;
	}

	async function selectLinkedSession(session: AcpSessionId): Promise<void> {
		// The initial shared selection read may revoke an attachment already in flight.
		// Follow the explicit link after bootstrap without publishing it to other devices.
		await sharedSelection.ready;
		linkedSelection = session;
		await selectSession(session, true, false);
	}

	/** The one place a selection opens a tab. `replacing` names the tab whose conversation
	 *  continues as `session`, so a compaction never leaves its stale source open beside it. */
	async function attachSelected(
		session: AcpSessionId,
		explicit: boolean,
		publish: boolean,
		replacing?: AcpSessionId,
	): Promise<void> {
		if (session === sessionId() && attachment() && !connecting() && !failedSession) return;
		const request = ++selection;
		const isCurrent = () => request === selection;
		failedSession = session;
		setConnecting(true);
		if (aiChatTabs.ids(TABS).includes(session)) {
			aiChatTabs.add(TABS, session);
			setSessionId(session);
			setConnectionId(null);
		}
		try {
			if ((await guard("reading conversation launches", readLaunches, isCurrent)) === null || !isCurrent()) return;
			if (launches()[session]) {
				if (await openCustom({ sessionId: session }, isCurrent, publish)) failedSession = null;
				return;
			}
			const target = await guard("finding the workspace", chatRoot, isCurrent);
			if (!target || !isCurrent()) return;
			const current = await guard("connecting to ego", () => connectDefault(target), isCurrent);
			if (!current || !isCurrent()) return;
			setRoot(target);
			setConnectionId(current.connectionId);
			let attached = session;
			if (!acpStore.attachment(current.connectionId, session)) {
				if (!acpStore.connection(current.connectionId)?.capabilities?.load) {
					setError("This agent cannot load saved conversations.");
					return;
				}
				const loaded = await loadSelected(current.connectionId, session, target, explicit, isCurrent);
				if (!loaded || !isCurrent()) return;
				attached = loaded;
			}
			binding = current;
			current.sessionId = attached;
			addSessionTab(attached, replacing);
			setSessionId(attached);
			failedSession = null;
			if (publish || attached !== session)
				await guard("saving conversation", () => remember(attached, replacing), isCurrent);
			if (isCurrent() && connection()?.capabilities?.list) void refreshSessions(current.connectionId, target);
		} finally {
			if (isCurrent()) setConnecting(false);
		}
	}

	/** Run one action, holding what it refused rather than throwing at the panel. */
	async function guard<T>(what: string, action: () => Promise<T>, isCurrent = () => true): Promise<T | null> {
		try {
			const result = await action();
			if (isCurrent()) setError(null);
			return isCurrent() ? result : null;
		} catch (failure) {
			appLogger.error("ai-chat", `${what} failed`, failure);
			if (isCurrent()) setError(describe(failure));
			return null;
		}
	}

	/** Replay one session, at most once at a time. `explicit` is a person asking
	 *  again, the only thing that retries a refused load. Answers whether the
	 *  session can be shown: false when this load failed or a refusal stands.
	 *  Background tab refusals stay cached for selection, never fail the visible tab. */
	async function replay(
		what: string,
		id: AcpConnectionId,
		session: AcpSessionId,
		target: string,
		explicit = false,
		isCurrent = () => connectionId() === id && sessionId() === session,
	): Promise<boolean> {
		// A connection taken back after a reload still holds its attachments,
		// and a second load of one is refused.
		if (acpStore.attachment(id, session)) return true;
		const key = `${id}/${session}`;
		let loading = replaying.get(key);
		if (!loading) {
			if (refused.has(key) && !explicit) {
				if (isCurrent()) setError(describe(refused.get(key)));
				return false;
			}
			refused.delete(key);
			loading = (async () => {
				try {
					await client.loadSession(id, session, target);
					return true;
				} catch (failure) {
					appLogger.error("ai-chat", `${what} failed`, failure);
					refused.set(key, failure);
					return false;
				}
			})();
			replaying.set(key, loading);
		}
		const shown = await loading;
		replaying.delete(key);
		if (!shown && isCurrent()) setError(describe(refused.get(key)));
		return shown;
	}

	/** A stale browser tab is selection intent, not proof that ego still has it.
	 * Replace only the exact missing-session refusal; admission, trust and I/O
	 * failures must stay visible and must never create another conversation. */
	async function loadSelected(
		id: AcpConnectionId,
		session: AcpSessionId,
		target: string,
		explicit = false,
		isCurrent = () => true,
	): Promise<AcpSessionId | null> {
		if (await replay("loading conversation", id, session, target, explicit, isCurrent)) return session;
		if (!isCurrent() || !missingSavedSession(refused.get(`${id}/${session}`), session)) return null;
		const replacement = await guard(
			"opening a replacement conversation",
			() => client.newSession(id, target),
			isCurrent,
		);
		if (!replacement || !isCurrent()) return null;
		// Replace only this client's stale tab, never delete a durable conversation.
		addSessionTab(replacement, session);
		return replacement;
	}

	/** The session to talk to, starting ego for it on first use. One start at a
	 *  time for the app: a second caller waits on the first. */
	function start(): Promise<Started | null> {
		if (binding && acpStore.connection(binding.connectionId)?.state !== "ready") binding = null;
		const current = binding;
		const selected = sessionId() ?? aiChatTabs.active(TABS) ?? current?.sessionId;
		if (current && selected && acpStore.attachment(current.connectionId, selected)) {
			setRoot(current.root);
			setConnectionId(current.connectionId);
			setSessionId(selected);
			current.sessionId = selected;
			return Promise.resolve({ connectionId: current.connectionId, sessionId: selected, fresh: false });
		}
		starting ??= launch().finally(() => {
			starting = null;
		});
		return starting;
	}

	async function launch(): Promise<Started | null> {
		await sharedSelection.ready;
		const request = selection;
		const isCurrent = () => request === selection;
		setConnecting(true);
		try {
			const hasMasterPrompt = await guard("reading conversation launches", readLaunches, isCurrent);
			if (hasMasterPrompt === null || !isCurrent()) return null;
			const selected = aiChatTabs.active(TABS);
			if (selected && launches()[selected]) {
				if (!(await openCustom({ sessionId: selected }, isCurrent, false))) return null;
				const current = binding;
				return current?.sessionId
					? { connectionId: current.connectionId, sessionId: current.sessionId, fresh: false }
					: null;
			}
			// The shared ACP process has no per-conversation launch instructions.
			if (!selected && hasMasterPrompt) {
				if (!(await openCustom({}, isCurrent))) return null;
				const current = binding;
				return current?.sessionId
					? { connectionId: current.connectionId, sessionId: current.sessionId, fresh: true }
					: null;
			}
			const target = await guard("finding the workspace", chatRoot, isCurrent);
			if (!target) return null;
			setRoot(target);
			if (!binding) {
				const connected = await guard("connecting to ego", () => connectDefault(target), isCurrent);
				if (!connected) return null;
				binding = connected;
			}
			const current = binding;
			setConnectionId(current.connectionId);
			const capabilities = acpStore.connection(current.connectionId)?.capabilities;
			const config = await guard(
				"reading saved conversation",
				() => invoke<{ ai_chat_sessions?: Record<string, string> }>("load_config"),
				isCurrent,
			);
			if (!config) return null;
			const saved = aiChatTabs.active(TABS);
			if (saved && !capabilities?.load) {
				setError("This agent cannot load saved conversations.");
				return null;
			}
			if (saved && capabilities?.load) {
				aiChatTabs.ensure(TABS, saved);
				setSessionId(saved);
				const loaded = await loadSelected(current.connectionId, saved, target, false, isCurrent);
				if (!loaded || !isCurrent()) {
					if (isCurrent()) failedSession = saved;
					return null;
				}
				current.sessionId = loaded;
				setSessionId(loaded);
				if (loaded !== saved) await guard("saving conversation", () => remember(loaded));
				for (const tab of aiChatTabs.ids(TABS)) {
					if (tab !== saved && !launches()[tab])
						await replay("replaying a chat tab", current.connectionId, tab, target);
				}
				if (capabilities?.list) void refreshSessions(current.connectionId, target);
				return { connectionId: current.connectionId, sessionId: loaded, fresh: false };
			}
			const session = await guard(
				"opening a session",
				() => client.newSession(current.connectionId, target),
				isCurrent,
			);
			if (!session) return null;
			current.sessionId = session;
			addSessionTab(session, null, true);
			setSessionId(session);
			await guard("saving conversation", () => remember(session));
			if (capabilities?.list) void refreshSessions(current.connectionId, target);
			return { connectionId: current.connectionId, sessionId: session, fresh: true };
		} finally {
			if (isCurrent()) setConnecting(false);
		}
	}

	const [sharedRevision, setSharedRevision] = createSignal(0);
	const [selectionReady, setSelectionReady] = createSignal(false);
	const sharedSelection = createAiChatSelectionSync((snapshot) => {
		// A request link is local navigation, not a follower of shared focus.
		if (linkedSelection && snapshot.sessionId !== linkedSelection) return;
		workspaceRoot = Promise.resolve(snapshot.workspace);
		if (defaultBinding && defaultBinding.root !== snapshot.workspace) {
			if (binding === defaultBinding) binding = null;
			defaultBinding = null;
		}
		const session = snapshot.sessionId;
		if (
			session === aiChatTabs.active(TABS) &&
			session === sessionId() &&
			(attachment() || selecting?.session === session)
		)
			return;
		aiChatTabs.adopt(TABS, session, snapshot.replacing);
		++selection; // Revoke an older attachment before it can republish stale focus.
		selecting = null; // The next open must not reuse that revoked same-session attempt.
		// A revoked attempt never clears "starting"; the effect below begins a
		// current attempt when the selection still needs one.
		setConnecting(false);
		failedSession = null;
		if (!session) {
			if (binding) binding.sessionId = null;
			setSessionId(null);
		}
		setSharedRevision((revision) => revision + 1);
	});
	onCleanup(() => sharedSelection.dispose());
	void sharedSelection.ready.then(() => setSelectionReady(true));

	// One attempt per open/configuration or owner-selection edge, never per
	// repository or stream update. Read the owner before starting any session.
	createEffect(() => {
		if (!active() || !settingsStore.isAcpConfigured()) return;
		sharedRevision();
		if (!selectionReady()) return;
		untrack(() => {
			const current = binding;
			const selected = linkedSelection ?? aiChatTabs.active(TABS);
			setSessionId(selected ?? current?.sessionId ?? null);
			if (!current || acpStore.connection(current.connectionId)?.state !== "ready") {
				if (selected && !starting) {
					void selectSession(selected, false, false);
					return;
				}
				const request = selection;
				void start().then((started) => {
					if (!started || request !== selection) return;
					setConnectionId(started.connectionId);
					setSessionId(started.sessionId);
					if (binding) setRoot(binding.root);
				});
				return;
			}
			setRoot(current.root);
			setConnectionId(current.connectionId);
			if (selected) void selectSession(selected, false, false);
			for (const tab of aiChatTabs.ids(TABS)) {
				if (
					tab !== selected &&
					!launches()[tab] &&
					!current.launch &&
					!acpStore.attachment(current.connectionId, tab)
				) {
					void replay("replaying a chat tab", current.connectionId, tab, current.root);
				}
			}
		});
	});

	const connection = (): AcpConnectionSnapshot | null => {
		const id = connectionId();
		return id ? acpStore.connection(id) : null;
	};

	const attachment = (): AcpAttachmentSnapshot | null => {
		const id = connectionId();
		const session = sessionId();
		return id && session ? acpStore.attachment(id, session) : null;
	};

	const canRetryProvider = () =>
		!!client.retryProvider &&
		connection()?.state === "ready" &&
		connection()?.capabilities?.egoRetryVersion === 1 &&
		attachment()?.state === "prompting" &&
		retryStatus()?.canForce === true;
	const retryProviderDisabled = () => retryPending() || requestedRetry() === retryStatus();

	async function retryProvider(): Promise<void> {
		const id = connectionId();
		const session = sessionId();
		const status = retryStatus();
		if (!id || !session || !status || !client.retryProvider || !canRetryProvider() || retryProviderDisabled()) return;
		setRequestedRetry(status);
		setRetryPending(true);
		try {
			const result = await client.retryProvider(id, session);
			if (result.state !== "rejected") return;
		} catch {
			// Keep the running turn and its automatic retry intact on a transport error.
		} finally {
			setRetryPending(false);
		}
		setRequestedRetry(null);
		toastsStore.add("Could not retry now", "The automatic retry is still scheduled.", "warn");
	}

	const noticedProfiles = new Set<AcpSessionId>();
	createEffect(() => {
		const current = attachment();
		if (!current?.profileWarnings?.length || noticedProfiles.has(current.sessionId)) return;
		noticedProfiles.add(current.sessionId);
		toastsStore.add("Repository ego profile", current.profileWarnings.join("\n"), "warn");
	});

	/** Only this session's questions. Another session on the same connection may
	 *  be blocked on its own, and answering it from here would answer blind. */
	const interactions = (): AcpPendingInteraction[] => {
		const id = connectionId();
		const session = sessionId();
		if (!id || !session) return [];
		return acpStore.interactions(id).filter((interaction) => interaction.sessionId === session);
	};

	// The mobile view unmounts while the existing terminal or file viewer is open.
	const [interventionsOpened, setInterventionsOpened] = createSignal<ReadonlySet<AcpHostRequestId>>(new Set());
	function markInterventionOpened(id: AcpHostRequestId): void {
		setInterventionsOpened((current) => new Set([...current, id]));
	}
	createEffect(() => {
		const open = new Set(interactions().map((request) => request.requestId));
		// Use the daemon's settlement, not a local Done click, to revoke the intervention.
		if (connectionId() && !connecting())
			setInterventionsOpened((current) => new Set([...current].filter((id) => open.has(id))));
	});

	const sendingPrompts = () => sending().filter((prompt) => !prompt.messageId && prompt.session === sessionId());
	async function retrySending(localId: number): Promise<void> {
		const prompt = sendingPrompts().find((item) => item.localId === localId && item.failed);
		// Resend is a new admission attempt, not another cancellation of the old turn.
		if (prompt) {
			const retry = { ...prompt, id: connectionId(), steerTurnId: undefined };
			setSending((pending) => pending.map((item) => (item.localId === localId ? retry : item)));
			await deliver(retry);
		}
	}
	function dismissUnconfirmed(localId: number): void {
		const prompt = sendingPrompts().find((item) => item.localId === localId && !item.failed && item.unconfirmed);
		if (prompt) setSending((pending) => pending.filter((item) => item !== prompt));
	}

	function userIdentity(entry: AcpTranscriptEntry): string {
		return entry.messageId ? `message:${entry.messageId}` : `row:${entry.id}`;
	}

	function awaitsAdmission(prompt: SendingPrompt): boolean {
		return !!prompt.dispatch && !prompt.failed && !prompt.unconfirmed && !prompt.messageId;
	}

	// SendingPrompt objects are replaced on receipt changes. Reuse an unchanged
	// row when only the transcript advances so Solid preserves its disclosure and focus.
	const receiptRows = new WeakMap<SendingPrompt, AcpTranscriptEntry>();

	function conversationEntries(session: AcpSessionId | null): AcpTranscriptEntry[] {
		const recorded = session ? acpTranscript.entries(session) : [];
		const local = sending().filter((prompt) => prompt.session === session);
		const waiting = local.filter(awaitsAdmission);
		const known = new Set(local.flatMap((prompt) => (prompt.messageId ? [prompt.messageId] : [])));
		// An echo has no submission key. Delay only newly seen user rows while they
		// might be ours; the actual transcript is untouched and releases on timeout.
		const visible = waiting.length
			? recorded.filter(
					(entry) =>
						entry.kind !== "user" ||
						(entry.messageId && known.has(entry.messageId)) ||
						waiting.every((prompt) => prompt.priorUsers?.has(userIdentity(entry))),
				)
			: recorded;
		const committed = new Set(
			recorded.flatMap((entry) => (entry.kind === "user" && entry.messageId ? [entry.messageId] : [])),
		);
		const rows: AcpTranscriptEntry[] = [];
		for (const prompt of local) {
			if (prompt.messageId && committed.has(prompt.messageId)) continue;
			let row = receiptRows.get(prompt);
			if (!row) {
				row = {
					id: `submission-${prompt.idempotencyKey}`,
					kind: "user",
					text: prompt.text || (prompt.files.length && !prompt.images.length ? "Attachment" : ""),
					images: prompt.images.map(({ mimeType, data }) => ({ mimeType, data })),
					messageId: prompt.messageId,
					acceptedDuringTurn: prompt.acceptedDuringTurn,
					delivery: {
						correction: prompt.correction,
						state: prompt.messageId
							? "confirmed"
							: prompt.failed
								? "failed"
								: prompt.unconfirmed
									? "uncertain"
									: "sending",
						failure: prompt.failure,
						files: prompt.files.map((file) => file.name),
						retry: () => void retrySending(prompt.localId),
						dismiss: () => dismissUnconfirmed(prompt.localId),
					},
				};
				receiptRows.set(prompt, row);
			}
			rows.push(row);
		}
		return [...visible, ...rows];
	}

	// The replayed/live user message now owns the row. Keep the receipt only until
	// that exact committed ID is visible, including when admission arrives first.
	createEffect(() => {
		const local = sending();
		const recorded = local.filter(
			(prompt) =>
				prompt.session &&
				prompt.messageId &&
				!local.some((other) => other.session === prompt.session && awaitsAdmission(other)) &&
				acpTranscript
					.entries(prompt.session)
					.some((entry) => entry.kind === "user" && entry.messageId === prompt.messageId),
		);
		if (recorded.length) setSending((pending) => pending.filter((prompt) => !recorded.includes(prompt)));
	});

	// A Fresh start link is replaced, never mutated. Build its divider and history
	// once so a streamed update keeps the same row objects and Solid keeps their DOM.
	const freshStartRows = new WeakMap<object, [AcpTranscriptEntry[], AcpTranscriptEntry[]]>();

	const entries = (): AcpTranscriptEntry[] => {
		const session = sessionId();
		if (!session) return conversationEntries(null);
		const segments: (readonly AcpTranscriptEntry[])[] = [conversationEntries(session)];
		for (let link = freshStarts()[session]; link; link = freshStarts()[link.source]) {
			// Only the entries that existed at the reset: the source tab stays open and
			// later turns there must not appear above this divider.
			const source = acpTranscript.entries(link.source).slice(0, link.count);
			let cached = freshStartRows.get(link);
			// Rebuild only when the source transcript loaded or was dropped since.
			if (cached?.[1].length !== source.length) {
				cached = [
					[{ id: `fresh-start-${link.source}`, kind: "freshStart", at: link.at }],
					source.map(({ messageId: _, ...entry }) => ({ ...entry, historical: true })),
				];
				freshStartRows.set(link, cached);
			}
			segments.push(...cached);
		}
		return segments.reverse().flat();
	};

	const phase = (): AcpChatPhase => {
		if (!settingsStore.isAcpConfigured() && !launches()[sessionId() ?? ""]?.executable) return "unconfigured";
		if (connecting()) return "starting";
		if (error()) return "failed";
		if (!connectionId() || !sessionId()) return "ready";
		return "live";
	};

	const compacting = (): boolean => {
		const source = compactingSource();
		return source != null && source.id === connectionId() && source.session === sessionId();
	};

	/** A turn is running, so the composer sends nothing and offers to stop. */
	const busy = (): boolean => {
		const state = attachment()?.state;
		return compacting() || state === "prompting" || state === "cancelling";
	};

	/** What the backend derived for this chat; null before the attachment exists. */
	const activity = () => attachment()?.activity ?? null;

	/**
	 * Show the working indicator: a running turn, or a tool or child the
	 * backend still reports live. Never an admission rule — `busy` alone
	 * decides whether the composer sends, so background child work cannot open
	 * a second prompt into an occupied turn or hold one back.
	 */
	const working = (): boolean => {
		const id = connectionId();
		return compacting() || (!!id && acpStore.isStreaming(id) && (busy() || activity()?.state === "busy"));
	};
	/** Steer targets the displayed running turn for cancel-then-replacement. */
	const canSteerTurn = () => {
		const current = attachment();
		return current?.state === "prompting" && current.activeTurn?.state === "running";
	};

	const held = (): boolean => {
		const state = attachment()?.state;
		return state === "paused" || state === "pause_pending";
	};

	function pair(): { id: AcpConnectionId; session: AcpSessionId } | null {
		const id = connectionId();
		const session = sessionId();
		return id && session && acpStore.attachment(id, session) ? { id, session } : null;
	}

	const pinnedRepo = () => aiChatTabs.pinnedRepo(TABS, sessionId() ?? "");
	const operatingRepo = () => pinnedRepo() ?? viewedRepo();
	// Publish the same effective hint typed sends use. Serialize context updates
	// so a slower HTTP request cannot restore an older pin after a newer clear.
	let contextUpdate = Promise.resolve();
	let publishedContext: string | null = null;
	createEffect(() => {
		if (!active()) {
			publishedContext = null;
			return;
		}
		const current = pair();
		const repo = operatingRepo();
		if (!current) {
			publishedContext = null;
			return;
		}
		const contextKey = JSON.stringify([current.id, current.session, repo]);
		if (contextKey === publishedContext) return;
		publishedContext = contextKey;
		contextUpdate = contextUpdate
			.then(async () => {
				await invoke("acp_session_set_viewed_repo", {
					connectionId: current.id,
					sessionId: current.session,
					viewedRepo: repo,
				});
			})
			.catch((failure: unknown) => {
				appLogger.error("ai-chat", "Failed to update chat repository context", failure);
			});
	});
	/** The button and slash command use the same manual compaction transition. */
	async function compact(): Promise<boolean> {
		const current = pair();
		if (!current) return false;
		const request = selection;
		while (compaction) {
			const source = compactingSource();
			if (source?.id === current.id && source.session === current.session) return compaction;
			await compaction;
			if (request !== selection || connectionId() !== current.id || sessionId() !== current.session) return false;
		}
		compaction = performCompact().finally(() => {
			compaction = null;
		});
		return compaction;
	}

	async function performCompact(): Promise<boolean> {
		const current = pair();
		if (!current) return false;
		if (connection()?.capabilities?.egoCompactVersion == null) {
			setError("This agent cannot compact conversations.");
			return false;
		}
		const request = selection;
		const isCurrent = () => request === selection && connectionId() === current.id && sessionId() === current.session;
		setCompactingSource(current);
		toastsStore.add("Compacting conversation", "Reducing context before continuing", "info");
		try {
			const compacted = await guard(
				"compacting the conversation",
				() => client.compact(current.id, current.session),
				isCurrent,
			);
			if (!compacted || !isCurrent()) return false;
			if (compacted.publication.kind === "not_published") {
				setError(`Compaction was not published: ${compacted.publication.diagnostic}`);
				return false;
			}
			// ACP v2: the session keeps its id and continues in the compacted successor.
			if (!attachment() || error()) return false;
			toastsStore.add("Conversation compacted", "Continuing in the compacted conversation", "info");
			const target = root();
			if (target && connection()?.capabilities?.list) void refreshSessions(connectionId()!, target);
			return true;
		} finally {
			setCompactingSource(null);
		}
	}

	// The dispatch reply names the turn that was running when the request went
	// out. Only the agent's answer for this exact submission proves admission.
	onCleanup(
		acpStore.onPromptOutcome((id, session, event) => {
			setSending((pending) =>
				pending.map((prompt) => {
					if (
						prompt.messageId ||
						prompt.session !== session ||
						prompt.idempotencyKey !== event.idempotencyKey ||
						(event.kind !== "promptAccepted" && prompt.id !== id)
					)
						return prompt;
					if (prompt.dispatch) {
						clearTimeout(confirmationTimers.get(prompt.dispatch));
						confirmationTimers.delete(prompt.dispatch);
					}
					return event.kind === "promptAccepted"
						? {
								...prompt,
								messageId: event.messageId,
								acceptedDuringTurn: event.duringTurn,
								failed: false,
								failure: undefined,
								unconfirmed: false,
								dispatch: undefined,
							}
						: // The SDK also uses JSON-RPC Internal Error for a lost reply. That is
							// not evidence the agent rejected the correction before insertion.
							prompt.correction && (event.code == null || event.code === -32603)
							? { ...prompt, unconfirmed: true, failure: event.message }
							: { ...prompt, failed: true, failure: event.message };
				}),
			);
		}),
	);

	async function deliver(prompt: SendingPrompt): Promise<void> {
		const request = selection;
		let dispatched = false;
		const update = (changes: Partial<SendingPrompt>) => {
			Object.assign(
				prompt,
				sending().find((item) => item.localId === prompt.localId),
			);
			Object.assign(prompt, changes);
			setSending((pending) => pending.map((item) => (item.localId === prompt.localId ? { ...prompt } : item)));
		};
		update({ id: prompt.id, failed: false, failure: undefined, unconfirmed: false });
		try {
			if (compacting() && compaction) {
				if (!(await compaction)) return;
				Object.assign(
					prompt,
					sending().find((item) => item.localId === prompt.localId),
				);
				if ((sessionId() ?? aiChatTabs.active(TABS)) !== prompt.session) return;
			}
			if (failedSession) {
				await selectSession(failedSession);
				if (failedSession) return;
			}
			// Attachment may replace both the connection and the source session. Adopt
			// only this receipt's current owner, never an unrelated selected tab.
			Object.assign(
				prompt,
				sending().find((item) => item.localId === prompt.localId),
			);
			if ((sessionId() ?? aiChatTabs.active(TABS)) !== prompt.session) return;
			let current = pair();
			if (!current) {
				const started = await start();
				current = started ? { id: started.connectionId, session: started.sessionId } : null;
			}
			Object.assign(
				prompt,
				sending().find((item) => item.localId === prompt.localId),
			);
			if (!current || current.session !== prompt.session || sessionId() !== prompt.session) return;
			const dispatch = Symbol();
			update({
				...current,
				dispatch,
				priorUsers: new Set(
					acpTranscript
						.entries(current.session)
						.filter((entry) => entry.kind === "user")
						.map(userIdentity),
				),
			});
			if (connectionId() === current.id && sessionId() === current.session) setError(null);
			confirmationTimers.set(
				dispatch,
				setTimeout(() => {
					confirmationTimers.delete(dispatch);
					setSending((pending) =>
						pending.map((item) =>
							item.dispatch === dispatch && awaitsAdmission(item) ? { ...item, unconfirmed: true } : item,
						),
					);
				}, PROMPT_CONFIRMATION_TIMEOUT_MS),
			);
			try {
				const args: Parameters<AcpChatClient["prompt"]> = [
					current.id,
					current.session,
					prompt.text,
					prompt.images,
					prompt.repo,
					prompt.files,
					prompt.idempotencyKey,
				];
				if (prompt.steerTurnId) args[8] = prompt.steerTurnId;
				const dispatching = client.prompt(...args);
				dispatches.set(prompt.localId, dispatching);
				try {
					await dispatching;
				} finally {
					dispatches.delete(prompt.localId);
				}
				dispatched = true;
			} catch (failure) {
				clearTimeout(confirmationTimers.get(dispatch));
				confirmationTimers.delete(dispatch);
				const owner = sending().find((item) => item.localId === prompt.localId);
				// An older dispatch error cannot overwrite a journal refusal or follow a replaced session.
				if (
					owner?.id !== current.id ||
					owner.session !== current.session ||
					owner.failed ||
					owner.unconfirmed ||
					owner.dispatch !== dispatch
				) {
					dispatched = true;
					return;
				}
				appLogger.error("ai-chat", "sending the turn failed", failure);
				if (connectionId() === current.id && sessionId() === current.session) setError(describe(failure));
				// A refusal the host answered was issued before anything was sent. Only
				// a lost reply may leave a sent correction in flight.
				if (owner.correction && !hostRefusal(failure)) {
					// Losing the invoke reply may leave a sent prompt in flight.
					update({ unconfirmed: true });
					dispatched = true;
					return;
				}
				throw failure;
			}
		} catch (failure) {
			update({ failure: describe(failure) });
		} finally {
			// A failed local dispatch keeps the payload for explicit retry.
			if (!dispatched) {
				if (!prompt.session && request === selection) update({ id: connectionId(), session: sessionId() });
				update({ failed: true });
			}
		}
	}

	return {
		messageActions: {
			reactions: () => messageReactions()[sessionId() ?? ""] ?? {},
			async send(messageId: string, text: string, action: MessageAction): Promise<void> {
				const current = pair();
				if (!current || !acpStore.isStreaming(current.id))
					throw new Error("Conversation unavailable. Action not sent; reconnect and retry.");
				++marksRevision;
				const receipt = await invoke<{ reactions: MessageReactions }>("acp_message_action", {
					connectionId: current.id,
					sessionId: current.session,
					request: { messageId, text, action },
				});
				++marksRevision;
				setMessageReactions((all) => ({ ...all, [current.session]: receipt.reactions }));
				// A slower receipt can follow another device's newer action; reread the owner.
				void refreshMarks();
			},
		},
		pinnedRepo,
		operatingRepo,
		toggleRepoPin(): void {
			const session = sessionId();
			if (session) aiChatTabs.pinRepo(TABS, session, pinnedRepo() ? null : viewedRepo());
		},
		/** The workspace every session runs in, once ego has been started. */
		root,
		/** The repository on screen, sent with each prompt as a hint. */
		viewedRepo,
		connectionId,
		sessionId,
		phase,
		error,
		clearError: () => setError(null),
		connection,
		attachment,
		interactions,
		interventionsOpened,
		markInterventionOpened,
		entries,
		reasoning: () => {
			const id = connectionId();
			const session = sessionId();
			return active() && id && session && acpStore.isStreaming(id) ? acpTranscript.reasoning(session, id) : null;
		},
		title: () => {
			const session = sessionId();
			return session ? acpTranscript.title(session) : null;
		},
		usage: () => {
			const session = sessionId();
			return session ? acpTranscript.usage(session) : null;
		},
		retry: () => (attachment()?.state === "cancelling" ? null : retry()),
		retryProvider,
		canRetryProvider,
		retryProviderDisabled,
		busy,
		/** Stop was asked and the agent has not confirmed it: only the agent's own idle settles the turn. */
		stopping: () => attachment()?.state === "cancelling",
		activity,
		working,
		workingLabel: () => {
			if (attachment()?.state === "cancelling") return "Stopping…";
			if (attachment()?.state === "pause_pending") return "Pause pending…";
			// The tool call already has a transcript entry. Do not let its short-lived
			// activity replace the turn's status or resize the bottom of the chat.
			if (busy()) return "Working…";
			const children = activity()?.children.length ?? 0;
			if (children === 1) return "Waiting for 1 delegated agent…";
			if (children > 1) return `Waiting for ${children} delegated agents…`;
			return "Working…";
		},
		canSteer: canSteerTurn,
		canSteerTurn,
		compacting,
		sendingPrompts,
		retrySending,
		held,

		capabilities: () => connection()?.capabilities ?? null,
		ensureStarted: async () => {
			if (failedSession) {
				await selectSession(failedSession);
				if (failedSession) return null;
			}
			const current = pair();
			return current ? current.session : ((await start())?.sessionId ?? null);
		},
		configOptions: (): AcpSessionConfigOption[] => attachment()?.configOptions ?? [],
		/** The session's settings are still being measured by ego. */
		configPending: (): boolean => attachment()?.configPending === true,
		/** Why ego could not set the session up, when it said so. */
		configFailure: (): string | null => attachment()?.configFailure ?? null,
		availableCommands: () => attachment()?.availableCommands ?? [],
		gap: () => {
			const id = connectionId();
			return id ? acpStore.gap(id) : null;
		},
		isStreaming: () => {
			const id = connectionId();
			return id ? acpStore.isStreaming(id) : false;
		},
		/** Durable sessions published by ego, newest first. */
		launch: () => (sessionId() ? (launches()[sessionId() as string] ?? null) : null),
		sessions: (): AcpListedSession[] => [
			...listedSessions(),
			...Object.entries(launches())
				.filter(([id]) => !listedSessions().some((row) => row.sessionId === id))
				.map(([sessionId, launch]) => ({
					sessionId,
					cwd: launch.workspace,
				})),
		],
		tabs: () => aiChatTabs.ids(TABS),
		tabTitle: (session: AcpSessionId) => aiChatTabs.title(TABS, session),
		renameTab: (session: AcpSessionId, title: string) => aiChatTabs.rename(TABS, session, title),
		tabActivity(session: AcpSessionId): "busy" | "awaiting" | "idle" | null {
			const source = compactingSource();
			for (const id of acpStore.connectionIds()) {
				if (acpStore.connection(id)?.state !== "ready") continue;
				const attached = acpStore.attachment(id, session);
				if (!attached || attached.state === "detached" || attached.state === "closed") continue;
				if (attached.activity?.state === "awaiting") return "awaiting";
				if (
					(source?.id === id && source.session === session) ||
					attached.state === "prompting" ||
					attached.state === "cancelling"
				)
					return "busy";
				return attached.activity?.state ?? (attached.state === "idle" ? "idle" : null);
			}
			return null;
		},

		/**
		 * Give up on the conversation the agent refused to reopen: close it on the
		 * agent, drop its tab and clear the refusal, so a new session replaces it.
		 */
		async closeFailed(): Promise<void> {
			const id = connectionId();
			const session = failedSession ?? sessionId();
			failedSession = null;
			setError(null);
			if (!session) return;
			if (id) {
				try {
					await client.closeSession(id, session);
				} catch (failure) {
					// The agent may already have dropped it; the new chat must still open.
					appLogger.warn("ai-chat", "closing the refused session failed", failure);
				}
			}
			aiChatTabs.close(TABS, session);
			if (binding?.sessionId === session) binding.sessionId = null;
			setSessionId(null);
			// The last tab survives aiChatTabs.close; a launch would restore the refused
			// session, so the new chat reuses the default connection instead.
			if (!binding) {
				const target = await chatRoot();
				setRoot(target);
				const current = await guard("connecting to ego", () => connectDefault(target));
				if (current) {
					binding = current;
					setConnectionId(current.connectionId);
				}
			}
		},

		async deleteSession(session: AcpSessionId): Promise<boolean> {
			await stopChatVoice(session);
			const id = connectionId();
			if (!id || !connection()?.capabilities?.delete) return false;
			// A custom launch may use another executable/store, so use its owner.
			const deleted = await guard("deleting the conversation", async () => {
				const owner =
					launches()[session] && session !== sessionId()
						? (await client.openConversation({ sessionId: session })).connection.connectionId
						: !launches()[session] && binding?.launch
							? (await connectDefault(await chatRoot())).connectionId
							: id;
				await client.deleteSession(owner, session);
				return true;
			});
			if (!deleted) return false;
			setListedSessions((rows) => rows.filter((row) => row.sessionId !== session));
			setLaunches((current) => {
				const next = { ...current };
				delete next[session];
				return next;
			});
			acpTranscript.clear(session);
			const wasSelected = sessionId() === session;
			const next = aiChatTabs.remove(TABS, session);
			if (binding?.sessionId === session) binding.sessionId = null;
			if (defaultBinding?.sessionId === session) defaultBinding.sessionId = null;
			if (wasSelected) {
				++selection;
				failedSession = null;
				setSessionId(null);
			}
			const request = selection;
			await guard("forgetting the deleted conversation", () =>
				updateAppConfig<{
					ai_chat_sessions?: Record<string, string>;
					ai_chat_launches?: Record<string, ChatLaunch>;
				}>((config) => {
					for (const [root, saved] of Object.entries(config.ai_chat_sessions ?? {})) {
						if (saved === session) {
							if (next) config.ai_chat_sessions![root] = next;
							else delete config.ai_chat_sessions![root];
						}
					}
					if (config.ai_chat_launches) delete config.ai_chat_launches[session];
				}),
			);
			if (wasSelected && next && request === selection) await selectSession(next);
			return true;
		},

		async closeTab(tab: AcpSessionId): Promise<void> {
			await stopChatVoice(tab);
			const { active, closed } = aiChatTabs.close(TABS, tab);
			if (!closed) return;
			const pending = sending().filter((prompt) => prompt.session === tab && prompt.dispatch && !prompt.failed);
			const owner = acpStore.connectionIds().find((id) => {
				const attached = acpStore.attachment(id, tab);
				return (
					acpStore.connection(id)?.state === "ready" &&
					(attached?.activeTurn?.state === "running" || pending.some((prompt) => prompt.id === id))
				);
			});
			const stopped = owner
				? (async () => {
						try {
							// The prompt IPC must reach the backend before cancellation can stop it.
							const inFlight = pending
								.filter((prompt) => prompt.id === owner)
								.flatMap((prompt) => {
									const dispatching = dispatches.get(prompt.localId);
									return dispatching ? [dispatching] : [];
								});
							if (inFlight.length) await Promise.allSettled(inFlight);
							await client.cancel(owner, tab);
						} catch (failure) {
							appLogger.error("ai-chat", "cancelling the closed tab's turn failed", failure);
							toastsStore.add(
								"Could not stop the closed conversation",
								`Conversation ${tab} may still be running. Reopen it and try Stop again. ${describe(failure)}`,
								"error",
							);
						}
					})()
				: Promise.resolve();
			// Closing another tab is not an explicit retry of the refused conversation.
			if (active && active !== failedSession) await selectSession(active);
			await stopped;
		},

		/** Send a turn, attaching ego first when the conversation is disconnected. */
		async send(
			text: string,
			images: Extract<AcpContentBlock, { type: "image" }>[] = [],
			files: { name: string; path: string }[] = [],
		): Promise<void> {
			if (!text.trim() && images.length === 0 && files.length === 0) return;
			const prompt: SendingPrompt = {
				localId: ++nextSendingId,
				idempotencyKey: randomUuid(),
				id: connectionId(),
				session: sessionId() ?? aiChatTabs.active(TABS),
				text,
				images: [...images],
				files: [...files],
				repo: operatingRepo(),
				correction: canSteerTurn(),
				steerTurnId: canSteerTurn() ? attachment()?.activeTurn?.turnId : undefined,
				failed: false,
			};
			setSending((pending) => [...pending, prompt]);
			await deliver(prompt);
		},

		suggestedReply(offerId: string) {
			const current = pair();
			return current ? acpStore.suggestedReply(current.id, current.session, offerId) : undefined;
		},

		async chooseSuggestedReply(offerId: string, text: string, source: AcpAnswerSource): Promise<void> {
			const current = pair();
			if (!current) {
				setError("This suggested reply is unavailable while the conversation is disconnected.");
				return;
			}
			await guard("choosing a suggested reply", () =>
				client.prompt(current.id, current.session, text, [], operatingRepo(), [], null, { offerId, source }),
			);
		},

		async cancel(): Promise<void> {
			const current = pair();
			if (!current) return;
			await guard("cancelling the turn", () => client.cancel(current.id, current.session));
		},

		/** The ACP v2 terminals of this conversation, by terminal id. */
		terminal(terminalId: string): AcpTerminal | undefined {
			const session = sessionId();
			return session ? acpTranscript.terminals(session)[terminalId] : undefined;
		},

		/** Stop one tool call that advertised `capabilities.cancel`; the turn goes on. */
		async cancelToolCall(toolCallId: string): Promise<void> {
			const current = pair();
			if (!current) return;
			await guard("stopping a tool call", () =>
				(client.cancelToolCall ?? acpClient.cancelToolCall)(current.id, current.session, toolCallId),
			);
		},

		async pause(): Promise<void> {
			const current = pair();
			if (!current) return;
			await guard("pausing the turn", () => client.pause(current.id, current.session));
		},

		async resume(): Promise<void> {
			const current = pair();
			if (!current) return;
			await guard("resuming the turn", () => client.resumeTurn(current.id, current.session));
		},

		async compact(): Promise<void> {
			await compact();
		},

		/** Branch this conversation at its tip into a new tab; the parent keeps its own. */
		async fork(atMessageId?: string): Promise<void> {
			const current = pair();
			const target = root();
			if (!current || !target) return;
			const child = await guard("forking the conversation", () =>
				atMessageId
					? client.forkSession(current.id, current.session, target, atMessageId)
					: client.forkSession(current.id, current.session, target),
			);
			if (child === null) return;
			await selectSession(child);
			if (connection()?.capabilities?.list) void refreshSessions(current.id, target);
		},

		async setOption(configId: string, value: AcpSessionConfigOptionValue): Promise<void> {
			const current = pair();
			if (!current) return;
			await guard("setting a session option", () =>
				client.setConfigOption(current.id, current.session, configId, value),
			);
		},

		async answerPermission(requestId: AcpHostRequestId, optionId: string, source?: AcpAnswerSource): Promise<void> {
			const id = connectionId();
			if (!id) return;
			await guard("answering a permission request", () =>
				source
					? client.answerPermission(id, requestId, optionId, source)
					: client.answerPermission(id, requestId, optionId),
			);
		},

		async cancelPermission(requestId: AcpHostRequestId, source?: AcpAnswerSource): Promise<void> {
			const id = connectionId();
			if (!id) return;
			await guard("dismissing a permission request", () =>
				source ? client.cancelPermission(id, requestId, source) : client.cancelPermission(id, requestId),
			);
		},

		async answerElicitation(
			requestId: AcpHostRequestId,
			action: AcpElicitationAction,
			source?: AcpAnswerSource,
		): Promise<void> {
			const id = connectionId();
			if (!id) return;
			await guard("answering a form", () =>
				source
					? client.answerElicitation(id, requestId, action, source)
					: client.answerElicitation(id, requestId, action),
			);
		},

		/** Open another conversation tab, starting ego when none is running. */
		async startSession(options?: ChatOpenRequest, freshStart = false): Promise<void> {
			const source = freshStart ? sessionId() : null;
			const count = source ? acpTranscript.entries(source).length : 0;
			if (sessionId()) await stopChatVoice(sessionId());
			linkedSelection = null;
			await sharedSelection.ready;
			sharedSelection.invalidate();
			const request = ++selection;
			selecting = null;
			const isCurrent = () => request === selection;
			setConnecting(true);
			try {
				const hasOverrides = options && Object.keys(options).length > 0;
				const hasMasterPrompt = hasOverrides || (await guard("reading conversation launches", readLaunches, isCurrent));
				if (hasMasterPrompt === null || !isCurrent()) return;
				if (hasMasterPrompt) {
					if (await openCustom(options ?? {}, isCurrent)) {
						failedSession = null;
						const session = sessionId();
						if (source && session && source !== session)
							setFreshStarts((links) => ({ ...links, [session]: { source, at: Date.now(), count } }));
					}
					return;
				}
				if (binding?.launch || !binding) {
					binding = defaultBinding;
					setConnectionId(binding?.connectionId ?? null);
					setSessionId(binding?.sessionId ?? null);
					const target = await guard("finding the workspace", chatRoot, isCurrent);
					if (!target || !isCurrent()) return;
					setRoot(target);
					// New chat never replays the saved selection or inherits its title.
					if (!binding) {
						const current = await guard("connecting to ego", () => connectDefault(target), isCurrent);
						if (!current || !isCurrent()) return;
						binding = current;
						setConnectionId(current.connectionId);
					}
				}
				const id = connectionId();
				const target = root();
				if (!id || !target) return;
				const session = await guard("opening a session", () => client.newSession(id, target), isCurrent);
				if (!session || !isCurrent()) return;
				if (source && source !== session)
					setFreshStarts((links) => ({ ...links, [session]: { source, at: Date.now(), count } }));
				if (binding) binding.sessionId = session;
				addSessionTab(session, !aiChatTabs.active(TABS) ? null : undefined);
				setSessionId(session);
				failedSession = null;
				await guard("saving conversation", () => remember(session), isCurrent);
				if (isCurrent() && connection()?.capabilities?.list) void refreshSessions(id, target);
			} finally {
				if (isCurrent()) setConnecting(false);
			}
		},

		selectSession,
		selectLinkedSession,

		/**
		 * Replace the process and pick the conversation back up.
		 *
		 * The recovery for a gap, and for a connection that died: the journal no
		 * longer holds what the cursor asks for, so a fresh process replays the
		 * history through `session/load` instead. An agent that cannot load starts
		 * a new session — an empty panel is honest, a silently truncated one is not.
		 */
		async recover(): Promise<void> {
			if (failedSession || !connectionId()) {
				const session = failedSession ?? sessionId();
				if (session) await selectSession(session);
				else await start();
				return;
			}
			const target = root();
			const id = connectionId();
			// Nothing was started, so there is nothing to replace: the refusal is
			// cleared and the next message starts ego again.
			if (!target || !id) {
				setError(null);
				return;
			}
			const previous = sessionId();
			if (previous && launches()[previous]) {
				await guard("disconnecting configured conversation", () => client.disconnect(id));
				await openCustom({ sessionId: previous }, () => true, false);
				return;
			}
			setConnecting(true);
			try {
				const snapshot = await guard("reconnecting to ego", () => client.reconnect(id, target));
				if (!snapshot) return;
				setConnectionId(snapshot.connectionId);
				binding = { connectionId: snapshot.connectionId, sessionId: null, root: target };
				defaultBinding = binding;
				let resumeId = previous;
				if (!resumeId) {
					const config = await guard("reading saved conversation", () =>
						invoke<{ ai_chat_sessions?: Record<string, string> }>("load_config"),
					);
					if (!config) return;
					resumeId = config.ai_chat_sessions?.[target] ?? null;
				}
				if (resumeId && snapshot.capabilities?.load) {
					const loaded = await loadSelected(snapshot.connectionId, resumeId, target, true);
					if (!loaded) {
						failedSession = resumeId;
						return;
					}
					binding.sessionId = loaded;
					setSessionId(loaded);
					if (loaded !== resumeId) await guard("saving conversation", () => remember(loaded));
					for (const tab of aiChatTabs.ids(TABS)) {
						if (tab !== resumeId && !launches()[tab])
							await replay("replaying a chat tab", snapshot.connectionId, tab, target, true);
					}
					if (snapshot.capabilities?.list) void refreshSessions(snapshot.connectionId, target);
					return;
				}
				const session = await guard("opening a session", () => client.newSession(snapshot.connectionId, target));
				if (!session) return;
				binding.sessionId = session;
				addSessionTab(session, !aiChatTabs.active(TABS) ? null : undefined, true);
				setSessionId(session);
				await guard("saving conversation", () => remember(session));
				if (snapshot.capabilities?.list) void refreshSessions(snapshot.connectionId, target);
			} finally {
				setConnecting(false);
			}
		},

		/** Stop ego for the app. The transcript stays: the panel is not where a
		 *  conversation is deleted. */
		async stop(): Promise<void> {
			if (sessionId()) await stopChatVoice(sessionId());
			const id = connectionId();
			if (!id) return;
			if (!binding?.launch) defaultBinding = null;
			binding = null;
			setConnectionId(null);
			// Selection and its transcript outlive the process. Reopening or Send
			// attaches this conversation again instead of presenting an empty one.
			await guard("disconnecting", () => client.disconnect(id));
		},
	};
}

export type AcpChat = ReturnType<typeof createAcpChat>;
