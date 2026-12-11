/**
 * The unsent composer text of a session, typed or dictated, kept so leaving the
 * session or a PWA reload does not lose it. Entries expire after the retention.
 */
const PREFIX = "tuic-mobile-dictation-partial:";
const keyFor = (sessionId: string) => `${PREFIX}${sessionId}`;
export const COMPOSER_DRAFT_RETENTION_MS = 7 * 24 * 60 * 60 * 1000;

interface StoredDraft {
	text: string;
	savedAt: number;
}

/** A plain string is an entry written before drafts carried a timestamp. */
function parse(raw: string): StoredDraft | null {
	if (!raw.startsWith("{")) return { text: raw, savedAt: Date.now() };
	try {
		const value = JSON.parse(raw) as Partial<StoredDraft>;
		return typeof value.text === "string" && typeof value.savedAt === "number"
			? { text: value.text, savedAt: value.savedAt }
			: null;
	} catch {
		return null;
	}
}

const expired = (draft: StoredDraft | null, now: number) => !draft || now - draft.savedAt > COMPOSER_DRAFT_RETENTION_MS;

/** Drop expired drafts of every session, including sessions that no longer exist. */
function pruneExpired(now: number): void {
	for (let i = localStorage.length - 1; i >= 0; i--) {
		const key = localStorage.key(i);
		if (!key?.startsWith(PREFIX)) continue;
		if (expired(parse(localStorage.getItem(key) ?? ""), now)) localStorage.removeItem(key);
	}
}

export function loadDictationPartial(sessionId: string): string {
	const now = Date.now();
	pruneExpired(now);
	const draft = parse(localStorage.getItem(keyFor(sessionId)) ?? "");
	return draft && !expired(draft, now) ? draft.text : "";
}

/** Saving an empty text removes the entry. */
export function saveDictationPartial(sessionId: string, text: string): void {
	if (!text) {
		clearDictationPartial(sessionId);
		return;
	}
	localStorage.setItem(keyFor(sessionId), JSON.stringify({ text, savedAt: Date.now() } satisfies StoredDraft));
}

export function clearDictationPartial(sessionId: string): void {
	localStorage.removeItem(keyFor(sessionId));
}
