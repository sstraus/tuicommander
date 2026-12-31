import { createSignal } from "solid-js";
import { createStore, produce, unwrap } from "solid-js/store";
import type { SendNowMode } from "../hooks/usePty";
import type {
	AcpConnectionId,
	AcpContentBlock,
	AcpPlanEntry,
	AcpSessionId,
	AcpSessionUpdate,
	AcpStreamFrame,
	AcpTerminal,
	AcpToolCall,
	AcpToolCallContent,
	AcpToolCallLocation,
} from "../types/acp";
import { egoMeta } from "../utils/egoMeta";
import { type AcpProviderRetry, parseProviderRetry, type RawProviderRetry } from "./acpProviderRetry";
import { foldTerminal } from "./acpTerminalOutput";
import { answeredByCompaction, reduceCardUpdate } from "./acpTranscriptUpdates";

/**
 * The conversation, as a person reads it.
 *
 * Kept apart from `acpStore` on purpose. That store holds protocol state — what
 * the connection is, where the cursor sits, which questions are open — and is
 * pinned field-for-field to the wire. This one holds a projection built for
 * rendering: chunks joined into a message, a tool call and its later updates
 * folded into one card, a plan replaced rather than appended. The two change at
 * different rates and for different reasons, and folding them together would
 * make every streamed character touch the object the connection list reads.
 *
 * Keyed by session rather than by connection: a session outlives the connection
 * that opened it — ego owns it, and reconnecting attaches to the same id — so a
 * transcript filed under the connection would be thrown away by a reconnect
 * that changed nothing a person can see.
 */

/**
 * What a card's button does, as ego's notice carries it in its `action`.
 *
 * Mirrors `NoticeAction` in ego-acp `project.rs`: the tag is `kind`, the payload
 * keys are snake_case on the wire. An action this client does not know is
 * dropped, leaving a card with text and no button.
 */
export type AcpNoticeAction =
	| { kind: "open_result"; path: string }
	| { kind: "answer"; questionId: string }
	| { kind: "approve"; requestId: string };

/** An image the person sent, kept as its ACP block carries it. */
export type AcpUserImage = Pick<Extract<AcpContentBlock, { type: "image" }>, "mimeType" | "data">;

export type AcpTranscriptEntry = {
	messageId?: string;
	inherited?: boolean;
	historical?: boolean;
	/** Decoded source text when the backend supplies a display projection. */
	originalText?: string;
} & (
	| {
			id: string;
			kind: "user";
			text: string;
			/** The prompt's ACP image blocks, shown above its text. */
			images?: AcpUserImage[];
			pending?: boolean;
			queuedCommandId?: number;
			sendNow?: SendNowMode;
			acceptedDuringTurn?: boolean;
			delivery?: {
				state: "sending" | "confirmed" | "uncertain" | "failed";
				correction: boolean;
				failure?: string;
				files: string[];
				retry: () => void;
				dismiss: () => void;
			};
	  }
	| { id: string; kind: "freshStart"; at: number }
	/** Host-owned history marker; never splits message/tool folding. */
	| { id: string; kind: "historyMarker"; text: string }
	| { id: string; kind: "agent"; text: string }
	| { id: string; kind: "thought"; text: string }
	| { id: string; kind: "tool"; call: AcpToolCall }
	/** One entry per `plan_update` planId. */
	| { id: string; kind: "plan"; entries: AcpPlanEntry[]; planId?: string }
	/**
	 * A card shown apart from the agent's prose: a v2 `notice`, a replayed
	 * `_it.straus.ego/card` or a compaction. `noticeId` is the
	 * identity a repeat is recognised by.
	 */
	| { id: string; kind: "notice"; text: string; action?: AcpNoticeAction; noticeId?: string; severity?: string }
	/** A turn that ended as something other than a finished answer. */
	| { id: string; kind: "settled"; stopReason: string }
	/** `providerFailure`: ego's turn failure code 1020 with `data.kind` `provider` (an expired login is one cause). */
	| { id: string; kind: "failed"; message: string; providerFailure?: true }
);

export type { AcpProviderRetry };

export interface AcpGoal {
	objective: string;
	goalId: string;
	goalState: string;
	goalStop: string | null;
	goalContinuationTurns: number;
	goalStatus: "running" | "stopped";
}

/** Presentation only. A null text seals a turn against late thought chunks. */
interface TransientReasoning {
	connectionId: AcpConnectionId;
	generation: number;
	turnId: string;
	sequence: number;
	text: string | null;
}

interface TranscriptState {
	reasoning: Record<AcpSessionId, TransientReasoning>;
	sessions: Record<AcpSessionId, AcpTranscriptEntry[]>;
	pendingCorrectionEchoes: Record<AcpSessionId, string[]>;
	titles: Record<AcpSessionId, string>;
	usage: Record<AcpSessionId, { used: number; size: number; cost?: { amount: number; currency: string } }>;
	turnHasReply: Record<AcpSessionId, boolean>;
	/** ego's provider-retry status while a turn waits to retry (`it.straus.ego/providerRetry`). */
	retries: Record<AcpSessionId, AcpProviderRetry>;
	goals: Record<AcpSessionId, AcpGoal>;
	/** Sessions whose replay reached `replay_complete`. A resume that ends without it was truncated. */
	replayComplete: Record<AcpSessionId, boolean>;
	replayHasCommittedReply: Record<AcpSessionId, boolean>;
	/** ACP v2 agent-owned terminals, by terminal id. A tool call names its terminal in `content`. */
	terminals: Record<AcpSessionId, Record<string, AcpTerminal>>;
	/** Next entry id. Monotonic across sessions; only distinctness matters. */
	nextId: number;
}

/**
 * The text inside a content block, or "" for a block that carries none.
 *
 * Images are kept apart (`imageOf`); rendering a block's JSON instead would put
 * a wall of base64 in the conversation.
 */
/** ego's `TURN_FAILED` code; `data.kind` names the cause. Matched by code, never by message text. */
const EGO_TURN_FAILED = 1020;

function isEgoProviderFailure(code: number | undefined, data: unknown): boolean {
	return code === EGO_TURN_FAILED && (data as { kind?: unknown } | null | undefined)?.kind === "provider";
}

function textOf(content: unknown): string {
	if (content && typeof content === "object" && (content as { type?: string }).type === "text") {
		return String((content as { text?: unknown }).text ?? "");
	}
	return "";
}

/** The image a content block carries, or nothing. */
function imageOf(content: unknown): AcpUserImage[] {
	if (!content || typeof content !== "object") return [];
	const { type, mimeType, data } = content as { type?: unknown; mimeType?: unknown; data?: unknown };
	return type === "image" && typeof mimeType === "string" && typeof data === "string" && data
		? [{ mimeType, data }]
		: [];
}

function originalTextOf(record: Record<string, unknown>): string | undefined {
	const meta = record._meta;
	if (!meta || typeof meta !== "object") return undefined;
	const text = (meta as Record<string, unknown>)["it.straus.tuicommander/originalText"];
	return typeof text === "string" ? text : undefined;
}

/**
 * Append text to the last entry when it is the same kind, or start a new one.
 *
 * Chunks are how a turn streams: one word per frame is normal. Kept as separate
 * entries they render as one word per bubble, and joining them at render time
 * would mean re-deriving the grouping on every frame.
 */
function appendChunk(
	draft: TranscriptState,
	entries: AcpTranscriptEntry[],
	kind: "user" | "agent" | "thought",
	text: string,
	messageId?: string,
	inherited?: boolean,
	originalText?: string,
): void {
	if (!text && originalText === undefined) return;
	const last = entries.findLast((entry) => entry.kind !== "historyMarker");
	if (
		last?.kind === kind &&
		last.inherited === inherited &&
		(!messageId || !last.messageId || last.messageId === messageId)
	) {
		if (last.originalText !== undefined || originalText !== undefined) {
			last.originalText = (last.originalText ?? last.text) + (originalText ?? text);
		}
		last.text += text;
		if (messageId) last.messageId = messageId;
		return;
	}
	entries.push({
		id: `e${draft.nextId}`,
		kind,
		text,
		...(originalText !== undefined ? { originalText } : {}),
		...(messageId ? { messageId } : {}),
		...(inherited ? { inherited } : {}),
	});
	draft.nextId += 1;
}

/**
 * Apply a v2 `agent_message`: the whole message, replacing what its chunks
 * accumulated. Returns the text now shown for it.
 *
 * Omitted content changes nothing here. An empty content removes the message:
 * that is the primer ego sends before replayed chunks, which then rebuild it.
 */
function upsertAgentMessage(
	draft: TranscriptState,
	entries: AcpTranscriptEntry[],
	record: Record<string, unknown>,
): string {
	const messageId = typeof record.messageId === "string" ? record.messageId : "";
	if (!messageId || record.content === undefined) return "";
	const text = Array.isArray(record.content) ? record.content.map(textOf).join("") : "";
	let kept: AcpTranscriptEntry | undefined;
	for (let index = 0; index < entries.length; ) {
		const entry = entries[index];
		if (entry.kind !== "agent" || entry.messageId !== messageId) index += 1;
		// A tool card can split one message into two bubbles; the whole message is one.
		else if (kept || !text) entries.splice(index, 1);
		else {
			kept = entry;
			index += 1;
		}
	}
	if (!text) return "";
	if (kept?.kind === "agent") {
		kept.text = text;
		return text;
	}
	entries.push({
		id: `e${draft.nextId}`,
		kind: "agent",
		text,
		messageId,
		...(egoMeta(record)?.inherited === true ? { inherited: true } : {}),
	});
	draft.nextId += 1;
	return text;
}

/** Fold a tool call, or an update to one, into the single card that shows it. */
function foldToolCall(draft: TranscriptState, entries: AcpTranscriptEntry[], update: Record<string, unknown>): void {
	const toolCallId = String(update.toolCallId ?? "");
	if (!toolCallId) return;
	const existing = entries.find((entry) => entry.kind === "tool" && entry.call.toolCallId === toolCallId);
	const fields: Partial<AcpToolCall> = {
		title: update.title as string | undefined,
		kind: update.kind as AcpToolCall["kind"],
		status: update.status as AcpToolCall["status"],
		content: update.content as AcpToolCallContent[] | undefined,
		locations: update.locations as AcpToolCallLocation[] | undefined,
		rawInput: update.rawInput,
		rawOutput: update.rawOutput,
		capabilities: update.capabilities as AcpToolCall["capabilities"],
	};
	if (existing?.kind === "tool") {
		// An update names only what changed. Copying the undefined ones over
		// would erase a title and a location list the first frame carried.
		for (const [key, value] of Object.entries(fields)) {
			if (value !== undefined) (existing.call as unknown as Record<string, unknown>)[key] = value;
		}
		return;
	}
	entries.push({
		id: `e${draft.nextId}`,
		kind: "tool",
		// A title is required by the protocol on the first frame, but an update
		// for a call this client never saw — a session loaded mid-flight — has
		// none, and an empty card is better than a dropped one.
		call: { toolCallId, title: (fields.title as string) ?? toolCallId, ...stripUndefined(fields) },
	});
	draft.nextId += 1;
}

function stripUndefined(fields: Partial<AcpToolCall>): Partial<AcpToolCall> {
	return Object.fromEntries(Object.entries(fields).filter(([, value]) => value !== undefined));
}

/** A terminal turn cannot leave its tool indicators showing work in progress. */
function settleToolCalls(entries: AcpTranscriptEntry[], status: "completed" | "failed"): void {
	for (const entry of entries) {
		if (
			entry.kind === "tool" &&
			(!entry.call.status || entry.call.status === "pending" || entry.call.status === "in_progress")
		) {
			entry.call.status = status;
		}
	}
}

/**
 * Apply a whole-message update. It names the message and carries its complete
 * content, so it replaces what the chunks of that message built; an unseen id
 * is a new message.
 */
function upsertMessage(
	draft: TranscriptState,
	entries: AcpTranscriptEntry[],
	kind: "user" | "thought",
	record: Record<string, unknown>,
): void {
	const content = Array.isArray(record.content) ? record.content : [];
	const written = content.map(textOf).join("");
	const images = kind === "user" ? content.flatMap(imageOf) : [];
	// An ego that journals only the prompt's text echoes an image-only prompt as one
	// empty text block; label textless user content that has no image to show.
	const text = written || (kind === "user" && content.length > 0 && !images.length ? "Image" : "");
	const messageId = typeof record.messageId === "string" ? record.messageId : undefined;
	const inherited = egoMeta(record)?.inherited === true ? true : undefined;
	const held = messageId ? entries.find((entry) => entry.kind === kind && entry.messageId === messageId) : undefined;
	if (held && (held.kind === "user" || held.kind === "thought")) {
		if (text) held.text = text;
		if (held.kind === "user" && images.length) held.images = images;
		return;
	}
	if (images.length) {
		// A message with images is whole: never fold it into the previous bubble.
		entries.push({
			id: `e${draft.nextId}`,
			kind: "user",
			text,
			images,
			...(messageId ? { messageId } : {}),
			...(inherited ? { inherited } : {}),
		});
		draft.nextId += 1;
		return;
	}
	appendChunk(draft, entries, kind, text, messageId, inherited);
}

function reduceUpdate(
	draft: TranscriptState,
	sessionId: AcpSessionId,
	entries: AcpTranscriptEntry[],
	update: AcpSessionUpdate,
): void {
	const record = update as unknown as Record<string, unknown>;
	switch (update.sessionUpdate) {
		case "session_info_update": {
			if (typeof record.title === "string" && record.title.trim()) draft.titles[sessionId] = record.title;
			// A patch: only a present key changes the status, and null clears it.
			const ego = egoMeta(record) as
				| (Partial<Record<keyof AcpGoal, unknown>> & {
						providerRetry?: RawProviderRetry | null;
				  })
				| undefined;
			// Goal snapshots are independent of worklist plans and other metadata patches.
			if (ego) {
				const { objective, goalId, goalState, goalStop, goalContinuationTurns, goalStatus } = ego;
				if (
					typeof objective === "string" &&
					typeof goalId === "string" &&
					goalId &&
					typeof goalState === "string" &&
					(goalStop === null || typeof goalStop === "string") &&
					typeof goalContinuationTurns === "number" &&
					Number.isSafeInteger(goalContinuationTurns) &&
					goalContinuationTurns >= 0 &&
					(goalStatus === "running" || goalStatus === "stopped")
				) {
					draft.goals[sessionId] = { objective, goalId, goalState, goalStop, goalContinuationTurns, goalStatus };
				}
			}
			if (ego && "providerRetry" in ego) {
				const raw = ego.providerRetry;
				if (raw && typeof raw.text === "string" && raw.text) {
					draft.retries[sessionId] = parseProviderRetry(raw, raw.text);
				} else delete draft.retries[sessionId];
			}
			break;
		}
		case "usage_update": {
			if (
				typeof record.used !== "number" ||
				!Number.isFinite(record.used) ||
				record.used < 0 ||
				typeof record.size !== "number" ||
				!Number.isFinite(record.size) ||
				record.size <= 0
			)
				break;
			const cost = record.cost;
			draft.usage[sessionId] = {
				used: record.used,
				size: record.size,
				...(cost &&
				typeof cost === "object" &&
				typeof (cost as { amount?: unknown }).amount === "number" &&
				Number.isFinite((cost as { amount: number }).amount) &&
				typeof (cost as { currency?: unknown }).currency === "string"
					? { cost: cost as { amount: number; currency: string } }
					: {}),
			};
			break;
		}
		case "user_message_chunk":
			appendChunk(
				draft,
				entries,
				"user",
				textOf(record.content),
				typeof record.messageId === "string" ? record.messageId : undefined,
				egoMeta(record)?.inherited === true ? true : undefined,
				originalTextOf(record),
			);
			break;
		case "user_message":
			upsertMessage(draft, entries, "user", record);
			break;
		case "agent_message_chunk":
			appendChunk(
				draft,
				entries,
				"agent",
				textOf(record.content),
				typeof record.messageId === "string" ? record.messageId : undefined,
				egoMeta(record)?.inherited === true ? true : undefined,
			);
			if (textOf(record.content)) draft.turnHasReply[sessionId] = true;
			break;
		case "agent_message":
			if (upsertAgentMessage(draft, entries, record)) {
				draft.turnHasReply[sessionId] = true;
				// Whole non-empty messages in a replay come from durable completed message items.
				if (!draft.replayComplete[sessionId]) draft.replayHasCommittedReply[sessionId] = true;
			}
			break;
		case "agent_thought_chunk":
			appendChunk(
				draft,
				entries,
				"thought",
				textOf(record.content),
				typeof record.messageId === "string" ? record.messageId : undefined,
				egoMeta(record)?.inherited === true ? true : undefined,
			);
			break;
		case "agent_thought":
			upsertMessage(draft, entries, "thought", record);
			break;
		// v2 has one tool-call frame: the first sight of an id creates the card.
		case "tool_call_update":
			foldToolCall(draft, entries, record);
			if (egoMeta(record)?.inherited === true) {
				const tool = entries.find((entry) => entry.kind === "tool" && entry.call.toolCallId === record.toolCallId);
				if (tool) tool.inherited = true;
			}
			break;
		case "terminal_update":
		case "terminal_output_chunk":
			foldTerminal((draft.terminals[sessionId] ??= {}), record);
			break;
		case "replay_complete":
			draft.replayComplete[sessionId] = true;
			break;
		default:
			// `notice`, `plan_update`, `plan_removed`, `compaction_update` and a
			// replayed card. `config_option_update` and anything a later protocol
			// version adds are not rendered by the transcript projection.
			reduceCardUpdate(draft, entries, record);
			break;
	}
}

/** Use host-owned dispatch and turn identity, never optimistic sends or replayed history. */
function reduceReasoning(draft: TranscriptState, frame: Extract<AcpStreamFrame, { kind: "event" }>): void {
	const { sessionId, turnId, connectionId, generation, sequence, event } = frame;
	if (!sessionId || !turnId) return;
	const current = draft.reasoning[sessionId];
	if (current?.connectionId === connectionId) {
		if (generation < current.generation || (generation === current.generation && sequence <= current.sequence)) return;
	}
	if (event.kind === "promptSent") {
		if (current?.connectionId === connectionId && current.generation === generation && current.turnId === turnId)
			return;
		draft.reasoning[sessionId] = { connectionId, generation, turnId, sequence, text: "" };
		return;
	}
	if (
		!current ||
		current.connectionId !== connectionId ||
		current.generation !== generation ||
		current.turnId !== turnId ||
		current.text === null
	)
		return;
	current.sequence = sequence;
	if (event.kind === "turnSettled" || event.kind === "turnFailed") {
		current.text = null;
		return;
	}
	if (event.kind !== "sessionUpdate") return;
	const update = event.update as unknown as Record<string, unknown>;
	// A reply that arrives whole (v2 `agent_message`) ends the thinking row as its first chunk would.
	if (
		update.sessionUpdate === "agent_message" &&
		egoMeta(update)?.inherited !== true &&
		Array.isArray(update.content) &&
		update.content.some(textOf)
	) {
		current.text = null;
		return;
	}
	const content = update.content as { type?: unknown; text?: unknown } | null;
	if (
		egoMeta(update)?.inherited === true ||
		content?.type !== "text" ||
		typeof content.text !== "string" ||
		!content.text
	)
		return;
	if (update.sessionUpdate === "agent_thought_chunk") current.text += content.text;
	else if (update.sessionUpdate === "agent_message_chunk") current.text = null;
}

const FIRST_REPLY_KEY = "tuic-ai-chat-first-reply";
const [hasSuccessfulReply, setHasSuccessfulReply] = createSignal(readFirstReply());

function readFirstReply(): boolean {
	try {
		return localStorage.getItem(FIRST_REPLY_KEY) === "1";
	} catch {
		return false;
	}
}

/** A transcript owned by one consumer, independent of other views of the same session. */
export function createAcpTranscript() {
	const [state, setState] = createStore<TranscriptState>({
		reasoning: {},
		sessions: {},
		pendingCorrectionEchoes: {},
		titles: {},
		usage: {},
		turnHasReply: {},
		retries: {},
		goals: {},
		replayComplete: {},
		replayHasCommittedReply: {},
		terminals: {},
		nextId: 1,
	});

	return {
		hasSuccessfulReply,
		state,

		/** Forget everything. Tests only. */
		reset(): void {
			setState({
				reasoning: {},
				sessions: {},
				titles: {},
				usage: {},
				turnHasReply: {},
				retries: {},
				goals: {},
				replayComplete: {},
				replayHasCommittedReply: {},
				terminals: {},
				nextId: 1,
			});
		},

		/**
		 * Drop one session's transcript and hand back what was dropped.
		 *
		 * Called before a `session/load`, which replays the whole history: without
		 * it the replay lands under what is already there and every message appears
		 * twice. The return value is what makes that safe to do *before* the load —
		 * a load that is refused leaves the panel live on a session whose
		 * conversation has been erased, and only the caller knows the request failed.
		 */
		clear(sessionId: AcpSessionId): AcpTranscriptEntry[] {
			// Unwrapped and copied: what comes back has to outlive the store node it
			// came from, and handing back a live proxy to an array this call is about
			// to delete is how a restore puts back an empty transcript.
			const removed = [...(unwrap(state.sessions[sessionId]) ?? [])];
			setState(
				produce((s: TranscriptState) => {
					delete s.reasoning[sessionId];
					delete s.sessions[sessionId];
					delete s.pendingCorrectionEchoes[sessionId];
					delete s.goals[sessionId];
					delete s.turnHasReply[sessionId];
					delete s.retries[sessionId];
					delete s.replayComplete[sessionId];
					delete s.replayHasCommittedReply[sessionId];
					delete s.terminals[sessionId];
				}),
			);
			return removed;
		},

		/**
		 * Put back a transcript `clear` removed, for a load that never happened.
		 *
		 * Replaces rather than merges, and does nothing for an empty list: the only
		 * caller is undoing its own `clear`, so anything now under that session id
		 * arrived after the failure and is fresher than what is being restored.
		 */
		restore(sessionId: AcpSessionId, entries: AcpTranscriptEntry[], goal?: AcpGoal | null): void {
			if (entries.length === 0 && !goal) return;
			setState(
				produce((s: TranscriptState) => {
					if (entries.length > 0) s.sessions[sessionId] = entries;
					if (goal && !s.goals[sessionId]) s.goals[sessionId] = goal;
				}),
			);
		},

		/**
		 * Read one frame for the conversation it belongs to.
		 *
		 * A frame with no session — a connection-level state change, a gap — is not
		 * part of any conversation and is dropped here; `acpStore` is where those
		 * are held.
		 */
		applyFrame(frame: AcpStreamFrame): void {
			if (frame.kind !== "event" || !frame.sessionId) return;
			const sessionId = frame.sessionId;
			const event = frame.event;
			if (
				((event.kind === "turnSettled" && event.stopReason === "end_turn" && state.turnHasReply[sessionId]) ||
					(event.kind === "sessionUpdate" &&
						event.update.sessionUpdate === "replay_complete" &&
						state.replayHasCommittedReply[sessionId])) &&
				!hasSuccessfulReply()
			) {
				setHasSuccessfulReply(true);
				try {
					localStorage.setItem(FIRST_REPLY_KEY, "1");
				} catch {
					// The in-memory receipt still works when storage is disabled.
				}
			}
			setState(
				produce((s: TranscriptState) => {
					reduceReasoning(s, frame);
					const entries = (s.sessions[sessionId] ??= []);
					if (event.kind === "turnStarted") {
						s.turnHasReply[sessionId] = false;
						return;
					}
					if (event.kind === "promptAccepted" && event.duringTurn) {
						const row = entries.find((entry) => entry.kind === "user" && entry.messageId === event.messageId);
						if (row?.kind === "user") row.acceptedDuringTurn = true;
						else {
							const pending = (s.pendingCorrectionEchoes[sessionId] ??= []);
							if (!pending.includes(event.messageId)) pending.push(event.messageId);
							if (pending.length > 100) pending.shift();
						}
						return;
					}
					if (event.kind === "sessionUpdate") {
						reduceUpdate(s, sessionId, entries, event.update);
						const update = event.update;
						if (update.sessionUpdate === "user_message" || update.sessionUpdate === "user_message_chunk") {
							const pending = s.pendingCorrectionEchoes[sessionId];
							const index = typeof update.messageId === "string" ? (pending?.indexOf(update.messageId) ?? -1) : -1;
							if (pending && index >= 0) {
								const row = entries.find((entry) => entry.kind === "user" && entry.messageId === update.messageId);
								if (row?.kind === "user") {
									row.acceptedDuringTurn = true;
									pending.splice(index, 1);
								}
							}
						}
						return;
					}
					// A prompt sent into a running turn that the agent did not insert:
					// say so, and leave the turn and its tools alone.
					if (event.kind === "promptRefused") {
						entries.push({ id: `e${s.nextId}`, kind: "failed", message: event.message });
						s.nextId += 1;
						return;
					}
					if (event.kind === "turnFailed") {
						delete s.retries[sessionId];
						settleToolCalls(entries, "failed");
						entries.push({
							id: `e${s.nextId}`,
							kind: "failed",
							message: event.message,
							...(isEgoProviderFailure(event.code, event.data) && { providerFailure: true as const }),
						});
						s.nextId += 1;
						return;
					}
					if (event.kind === "turnSettled") {
						delete s.retries[sessionId];
						settleToolCalls(entries, event.stopReason === "end_turn" ? "completed" : "failed");
					}
					if (
						event.kind === "turnSettled" &&
						(event.stopReason !== "end_turn" || !(s.turnHasReply[sessionId] || answeredByCompaction(entries)))
					) {
						// A turn that ended because it was cancelled, refused or ran
						// out of room ended without answering, and a transcript that
						// just stops there reads as the agent falling silent.
						entries.push({
							id: `e${s.nextId}`,
							kind: "settled",
							stopReason: s.turnHasReply[sessionId]
								? event.stopReason
								: event.stopReason === "end_turn"
									? "empty"
									: event.stopReason,
						});
						s.nextId += 1;
					}
				}),
			);
		},

		/** Insert host history metadata without starting a new transcript identity. */
		noteHistory(sessionId: AcpSessionId, text: string): void {
			setState(
				produce((s: TranscriptState) => {
					(s.sessions[sessionId] ??= []).push({ id: `e${s.nextId}`, kind: "historyMarker", text });
					s.nextId += 1;
				}),
			);
		},

		/** A replay ended in a failure before `replay_complete`: tell the person the history is short. */
		noteTruncatedReplay(sessionId: AcpSessionId): void {
			setState(
				produce((s: TranscriptState) => {
					if (s.replayComplete[sessionId]) return;
					const entries = (s.sessions[sessionId] ??= []);
					entries.push({
						id: `e${s.nextId}`,
						kind: "notice",
						text: "The conversation history may be incomplete: the replay ended before it finished.",
					});
					s.nextId += 1;
				}),
			);
		},

		/**
		 * Mark where this window lost part of a conversation it shows: the stream
		 * fell behind the journal, and reading on starts at the oldest event the
		 * host still holds. A session this window never showed has no hole to mark.
		 */
		noteMissed(sessionId: AcpSessionId): void {
			setState(
				produce((s: TranscriptState) => {
					const entries = s.sessions[sessionId];
					if (!entries) return;
					entries.push({
						id: `e${s.nextId}`,
						kind: "notice",
						text: "Part of this conversation did not reach this window; the updates below continue from the oldest one the host still holds.",
					});
					s.nextId += 1;
				}),
			);
		},

		/**
		 * Settle the calls a replayed history left unfinished.
		 *
		 * A session that ended mid-call — a permission never answered, a crashed
		 * process — has `tool_call` and `in_progress` in its journal and nothing
		 * after, so no `turnSettled` ever arrives to close them. `failed` because
		 * ACP has no "unknown" status and the call did not complete; it is the status
		 * `settleToolCalls` already gives a turn that did not end. ego does not say
		 * on `session/load` whether a turn is still running, so this is a reading of
		 * the journal, not of the session: a live call's next update overwrites it.
		 */
		settleReplayed(sessionId: AcpSessionId): void {
			setState(
				produce((s: TranscriptState) => {
					const entries = s.sessions[sessionId];
					if (entries) settleToolCalls(entries, "failed");
				}),
			);
		},

		/**
		 * What the user typed, shown before the agent has echoed it back.
		 *
		 * Returns the entry's id so the caller can take it back. The message is put
		 * on screen before the prompt is sent — that is the point of it — so a prompt
		 * the backend refuses would otherwise leave a turn the agent never received
		 * sitting in the conversation, indistinguishable from one it ignored.
		 */
		noteUserMessage(sessionId: AcpSessionId, text: string): string {
			const id = `e${state.nextId}`;
			setState(
				produce((s: TranscriptState) => {
					const entries = (s.sessions[sessionId] ??= []);
					entries.push({ id, kind: "user", text });
					s.nextId += 1;
				}),
			);
			return id;
		},

		/**
		 * Take back an entry that turned out not to have happened.
		 *
		 * By id rather than by position: frames keep arriving while a prompt is in
		 * flight, so "the last entry" is not reliably the one being withdrawn.
		 */
		dropEntry(sessionId: AcpSessionId, entryId: string): void {
			setState(
				produce((s: TranscriptState) => {
					const entries = s.sessions[sessionId];
					if (!entries) return;
					const index = entries.findIndex((entry) => entry.id === entryId);
					if (index >= 0) entries.splice(index, 1);
				}),
			);
		},

		/** Hide presentation on stream teardown while retaining every transcript entry. */
		stopReasoning(connectionId: AcpConnectionId, sessionId?: AcpSessionId): void {
			setState(
				produce((s: TranscriptState) => {
					for (const [session, current] of Object.entries(s.reasoning)) {
						if (current.connectionId === connectionId && (!sessionId || session === sessionId)) current.text = null;
					}
				}),
			);
		},

		/** Empty text means an accepted turn is waiting for its first public thought. */
		reasoning(sessionId: AcpSessionId, connectionId: AcpConnectionId): string | null {
			const current = state.reasoning[sessionId];
			return current?.connectionId === connectionId ? current.text : null;
		},

		entries(sessionId: AcpSessionId): AcpTranscriptEntry[] {
			return state.sessions[sessionId] ?? [];
		},

		/** The ACP v2 terminals of one session, by terminal id. */
		terminals(sessionId: AcpSessionId): Record<string, AcpTerminal> {
			return state.terminals[sessionId] ?? {};
		},

		title(sessionId: AcpSessionId): string | null {
			return state.titles[sessionId] ?? null;
		},

		goal(sessionId: AcpSessionId): AcpGoal | null {
			return state.goals[sessionId] ?? null;
		},

		/** ego's provider-retry line for a turn waiting to retry, or null. */
		retry(sessionId: AcpSessionId): AcpProviderRetry | null {
			return state.retries[sessionId] ?? null;
		},

		usage(sessionId: AcpSessionId): { used: number; size: number; cost?: { amount: number; currency: string } } | null {
			return state.usage[sessionId] ?? null;
		},
	};
}

export const acpTranscript = createAcpTranscript();
