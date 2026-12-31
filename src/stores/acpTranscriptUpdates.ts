import type { AcpPlanEntry } from "../types/acp";
import { egoMeta } from "../utils/egoMeta";
import type { AcpNoticeAction, AcpTranscriptEntry } from "./acpTranscript";

/**
 * The ACP v2 standard updates the transcript draws as cards: `notice`, the
 * replayed `_it.straus.ego/card`, `plan_update`, `plan_removed` and
 * `compaction_update`. Each folds into the entries of the session it arrived
 * on; none of them names another session.
 */

/** The part of the transcript state these reducers need: the next entry id. */
interface EntryIds {
	nextId: number;
}

function noticeAction(raw: unknown): AcpNoticeAction | undefined {
	const action = raw as { kind?: unknown; path?: unknown; question_id?: unknown; request_id?: unknown } | null;
	if (!action || typeof action !== "object") return undefined;
	if (action.kind === "open_result" && typeof action.path === "string" && action.path)
		return { kind: "open_result", path: action.path };
	if (action.kind === "answer" && typeof action.question_id === "string" && action.question_id)
		return { kind: "answer", questionId: action.question_id };
	if (action.kind === "approve" && typeof action.request_id === "string" && action.request_id)
		return { kind: "approve", requestId: action.request_id };
	return undefined;
}

/**
 * Add one notice card. Every card shape ends here: the standard `notice`,
 * the replayed `_it.straus.ego/card` and a compaction.
 *
 * A card is one whole message. Chunk-joining it would glue it onto the
 * agent's last reply, and the next reply onto it. A card that carries an id is
 * shown once: the id is what ego gives a client to recognise a repeat.
 */
export function pushNotice(
	draft: EntryIds,
	entries: AcpTranscriptEntry[],
	text: unknown,
	action: unknown,
	inherited: unknown,
	card: { noticeId?: unknown; severity?: unknown } = {},
): void {
	if (typeof text !== "string" || !text) return;
	const noticeId = typeof card.noticeId === "string" && card.noticeId ? card.noticeId : undefined;
	if (noticeId && entries.some((entry) => entry.kind === "notice" && entry.noticeId === noticeId)) return;
	entries.push({
		id: `e${draft.nextId}`,
		kind: "notice",
		text,
		action: noticeAction(action),
		...(noticeId ? { noticeId } : {}),
		...(typeof card.severity === "string" ? { severity: card.severity } : {}),
		...(inherited === true ? { inherited: true } : {}),
	});
	draft.nextId += 1;
}

const COMPACTED = "Conversation compacted";
const COMPACTION_ID = "compaction:";

/** What a compaction card says for each status; an unknown status is still running. */
function compactionText(status: unknown, error: unknown): string {
	if (status === "completed") return COMPACTED;
	if (status === "cancelled") return "Compaction cancelled";
	if (status === "failed")
		return typeof error === "string" && error ? `Compaction failed: ${error}` : "Compaction failed";
	return "Compacting the conversation…";
}

/**
 * A compaction is one card in the session it compacts, patched in place. v2
 * keeps the session id, so there is no successor to move the tab to.
 */
function foldCompaction(draft: EntryIds, entries: AcpTranscriptEntry[], record: Record<string, unknown>): void {
	if (typeof record.compactionId !== "string" || !record.compactionId) return;
	const noticeId = `${COMPACTION_ID}${record.compactionId}`;
	const held = entries.find((entry) => entry.kind === "notice" && entry.noticeId === noticeId);
	// Omitted leaves the status as it is; `null` resets it to in progress.
	if (held?.kind === "notice" && record.status === undefined) return;
	const text = compactionText(record.status, record.error);
	const severity = record.status === "failed" ? "error" : "info";
	if (held?.kind === "notice") {
		held.text = text;
		held.severity = severity;
		return;
	}
	pushNotice(draft, entries, text, undefined, undefined, { noticeId, severity });
}

/**
 * Whether the last turn was a `/compact` that succeeded: its card is the answer. A compaction that
 * the agent makes on its own during another prompt does not answer that prompt.
 */
export function answeredByCompaction(entries: AcpTranscriptEntry[]): boolean {
	const asked = entries.findLastIndex((entry) => entry.kind === "user");
	const prompt = entries[asked];
	return (
		prompt?.kind === "user" &&
		/^\s*\/compact(\s|$)/.test(prompt.text) &&
		entries
			.slice(asked + 1)
			.some((entry) => entry.kind === "notice" && entry.noticeId?.startsWith(COMPACTION_ID) && entry.text === COMPACTED)
	);
}

/** Replace the whole plan with this id, or add it. */
function foldPlan(draft: EntryIds, entries: AcpTranscriptEntry[], plan: unknown): void {
	const content = plan as { type?: unknown; planId?: unknown; entries?: unknown } | null;
	if (!content || typeof content !== "object" || typeof content.planId !== "string" || !content.planId) return;
	// DEFERRED (2026-11-29) — a `markdown` plan (or a later content type) is not
	// drawn: ego sends `items` only. It still replaces the steps held under its
	// id, so nothing stale stays on screen.
	const planEntries =
		content.type === "items" && Array.isArray(content.entries) ? (content.entries as AcpPlanEntry[]) : [];
	const held = entries.find((entry) => entry.kind === "plan" && entry.planId === content.planId);
	if (held?.kind === "plan") {
		held.entries = planEntries;
		return;
	}
	entries.push({ id: `e${draft.nextId}`, kind: "plan", planId: content.planId, entries: planEntries });
	draft.nextId += 1;
}

/** Fold one standard card update. Returns false for an update that is not one. */
export function reduceCardUpdate(
	draft: EntryIds,
	entries: AcpTranscriptEntry[],
	record: Record<string, unknown>,
): boolean {
	const ego = egoMeta(record);
	switch (record.sessionUpdate) {
		case "notice": {
			// The standard has a title and an optional detail; a card has one body.
			const title = typeof record.title === "string" ? record.title : "";
			const detail = typeof record.description === "string" && record.description ? `\n\n${record.description}` : "";
			pushNotice(draft, entries, title && title + detail, ego?.action, ego?.inherited, {
				noticeId: ego?.noticeId,
				severity: record.severity,
			});
			return true;
		}
		case "_it.straus.ego/card":
			pushNotice(draft, entries, record.text, record.action, ego?.inherited, {
				noticeId: record.id,
				severity: record.severity,
			});
			return true;
		case "plan_update":
			foldPlan(draft, entries, record.plan);
			return true;
		case "plan_removed": {
			const index = entries.findIndex((entry) => entry.kind === "plan" && entry.planId === record.planId);
			if (index >= 0 && typeof record.planId === "string") entries.splice(index, 1);
			return true;
		}
		case "compaction_update":
			foldCompaction(draft, entries, record);
			return true;
		default:
			return false;
	}
}
