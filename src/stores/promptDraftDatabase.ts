const PARKED_DB = "tuic-ai-chat-parked-drafts";
export const PARKED_STORE = "drafts";
/** Unsent composer text per session, so a reload or an evicted mobile page keeps it. */
export const ACTIVE_STORE = "active";
/** Active drafts older than this are dropped when the database opens. */
export const ACTIVE_DRAFT_RETENTION_MS = 7 * 24 * 60 * 60 * 1000;
let database: Promise<IDBDatabase | null> | undefined;

function pruneExpiredActive(db: IDBDatabase, now: number): void {
	try {
		const request = db.transaction(ACTIVE_STORE, "readwrite").objectStore(ACTIVE_STORE).openCursor();
		request.onsuccess = () => {
			const cursor = request.result;
			if (!cursor) return;
			const savedAt = (cursor.value as { savedAt?: unknown }).savedAt;
			if (typeof savedAt !== "number" || now - savedAt > ACTIVE_DRAFT_RETENTION_MS) cursor.delete();
			cursor.continue();
		};
	} catch {
		// Pruning is housekeeping; a failure leaves drafts for the next open.
	}
}

export function openPromptDraftDatabase(): Promise<IDBDatabase | null> {
	if (database) return database;
	if (typeof indexedDB === "undefined") return Promise.resolve(null);
	database = new Promise((resolve) => {
		try {
			const request = indexedDB.open(PARKED_DB, 2);
			request.onupgradeneeded = () => {
				const db = request.result;
				if (!db.objectStoreNames.contains(PARKED_STORE)) db.createObjectStore(PARKED_STORE);
				if (!db.objectStoreNames.contains(ACTIVE_STORE)) db.createObjectStore(ACTIVE_STORE);
			};
			request.onsuccess = () => {
				pruneExpiredActive(request.result, Date.now());
				resolve(request.result);
			};
			request.onerror = () => resolve(null);
			request.onblocked = () => resolve(null);
		} catch {
			resolve(null);
		}
	});
	return database;
}
