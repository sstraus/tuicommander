import { createSignal } from "solid-js";
import maxImageBytes from "../shared/acp-image-limit.json";
import type { AcpContentBlock } from "../types/acp";
import { remainingDraft } from "../utils/remainingDraft";
import { ACTIVE_STORE, openPromptDraftDatabase, PARKED_STORE } from "./promptDraftDatabase";

export const MAX_PASTED_IMAGE_BYTES = maxImageBytes;
const ACTIVE_PERSIST_DELAY_MS = 400;

/** The save of every owner with an unsaved edit. One page listener runs them all. */
const pendingSaves = new Set<() => void>();

if (typeof document !== "undefined") {
	// A hidden mobile page may be evicted without another event; save what is pending.
	const flushPending = () => {
		for (const save of [...pendingSaves]) save();
	};
	globalThis.addEventListener?.("pagehide", flushPending);
	document.addEventListener("visibilitychange", () => {
		if (document.visibilityState === "hidden") flushPending();
	});
}
const IMAGE_TYPES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]);

export interface StagedImage {
	src: string;
	size: number;
	block: Extract<AcpContentBlock, { type: "image" }>;
}

export interface StagedFile {
	name: string;
	path: string;
}

export function createPromptDraft() {
	/**
	 * What the person has typed but not sent yet.
	 *
	 * The host retains this owner across editor mounts. Each owner isolates its
	 * active, parked and attachment state; persistence retains the existing AI Chat
	 * keys and uses a terminal prefix for PTY drafts.
	 */
	const [text, setTextNow] = createSignal("");
	const [focusRequested, setFocusRequested] = createSignal<string | null>(null);
	const [images, setImagesNow] = createSignal<StagedImage[]>([]);
	const [files, setFilesNow] = createSignal<StagedFile[]>([]);
	// Edits save the active draft after a short pause; session switches and
	// hydration use the `*Now` setters so they never overwrite a stored draft.
	const setText = (value: string | ((current: string) => string)) => {
		setTextNow(value);
		scheduleActivePersist();
	};
	const setImages = (value: StagedImage[] | ((current: StagedImage[]) => StagedImage[])) => {
		setImagesNow(value);
		scheduleActivePersist();
	};
	const setFiles = (value: StagedFile[] | ((current: StagedFile[]) => StagedFile[])) => {
		setFilesNow(value);
		scheduleActivePersist();
	};
	interface DraftContent {
		text: string;
		images: StagedImage[];
		files: StagedFile[];
	}
	interface StoredDraft extends DraftContent {
		pastes: [string, string][];
	}
	const drafts = new Map<string, DraftContent>();
	const [parked, setParked] = createSignal<DraftContent | null>(null);
	const [storageError, setStorageError] = createSignal(false);
	const parkedDrafts = new Map<string, DraftContent>();
	const pastedText = new Map<string, string>();
	let activeSession = "";
	let activated = false;
	let revision = 0;
	let pendingBytes = 0;
	let pasteNumber = 0;
	let activePersistTimer: ReturnType<typeof setTimeout> | undefined;
	let activeSave: Promise<void> | undefined;

	function persistParked(session: string, draft: DraftContent | null): void {
		if (!activated) return;
		void openPromptDraftDatabase().then((db) => {
			if (!db) {
				if (draft) setStorageError(true);
				return;
			}
			try {
				const transaction = db.transaction(PARKED_STORE, "readwrite");
				transaction.oncomplete = () => setStorageError(false);
				transaction.onerror = () => setStorageError(true);
				transaction.onabort = () => setStorageError(true);
				const store = transaction.objectStore(PARKED_STORE);
				if (draft) {
					const pastes = [...pastedText].filter(([marker]) => draft.text.includes(marker));
					store.put({ ...draft, pastes } satisfies StoredDraft, session);
				} else {
					store.delete(session);
				}
			} catch {
				setStorageError(true);
			}
		});
	}

	function hydrateParked(session: string, atRevision: number): void {
		void openPromptDraftDatabase().then((db) => {
			if (!db) return;
			const request = db.transaction(PARKED_STORE, "readonly").objectStore(PARKED_STORE).get(session);
			request.onsuccess = () => {
				const saved = request.result as StoredDraft | undefined;
				if (!saved || activeSession !== session || revision !== atRevision || parked()) return;
				for (const [marker, value] of saved.pastes) {
					pastedText.set(marker, value);
					pasteNumber = Math.max(pasteNumber, Number(marker.match(/#(\d+)/)?.[1] ?? 0));
				}
				setParked({ text: saved.text, images: saved.images, files: saved.files ?? [] });
				parkedDrafts.set(session, { text: saved.text, images: saved.images, files: saved.files ?? [] });
			};
		});
	}

	function writeActive(session: string, draft: DraftContent | null): Promise<void> {
		// Capture paste ownership before an asynchronous database open or owner release.
		const pastes = [...pastedText].filter(([marker]) => draft?.text.includes(marker));
		return openPromptDraftDatabase().then((db) => {
			if (!db) return;
			return new Promise<void>((resolve) => {
				try {
					const transaction = db.transaction(ACTIVE_STORE, "readwrite");
					transaction.oncomplete = () => resolve();
					transaction.onerror = () => resolve();
					transaction.onabort = () => resolve();
					const store = transaction.objectStore(ACTIVE_STORE);
					if (draft && (draft.text.trim() || draft.images.length || draft.files.length)) {
						store.put({ ...draft, pastes, savedAt: Date.now() }, session);
					} else {
						store.delete(session);
					}
				} catch {
					// Resolve even though the draft was not saved. Awaiting this promise
					// therefore does not prove that the draft survived in IndexedDB.
					resolve();
				}
			});
		});
	}

	function flushActive(): Promise<void> {
		// An untouched owner may still be hydrating; its empty signals are not a deletion.
		if (activePersistTimer === undefined) return activeSave ?? Promise.resolve();
		clearTimeout(activePersistTimer);
		activePersistTimer = undefined;
		pendingSaves.delete(flushActive);
		activeSave = writeActive(activeSession, { text: text(), images: images(), files: files() });
		return activeSave;
	}

	function scheduleActivePersist(): void {
		if (!activated) return;
		clearTimeout(activePersistTimer);
		activePersistTimer = setTimeout(flushActive, ACTIVE_PERSIST_DELAY_MS);
		pendingSaves.add(flushActive);
	}

	/** Restore a stored draft unless the person already typed into this session. */
	function hydrateActive(session: string, atRevision: number): void {
		void openPromptDraftDatabase().then((db) => {
			if (!db) return;
			const request = db.transaction(ACTIVE_STORE, "readonly").objectStore(ACTIVE_STORE).get(session);
			request.onsuccess = () => {
				const saved = request.result as (StoredDraft & { savedAt: number }) | undefined;
				if (!saved || activeSession !== session || revision !== atRevision) return;
				if (text() || images().length || files().length) return;
				for (const [marker, value] of saved.pastes) {
					pastedText.set(marker, value);
					pasteNumber = Math.max(pasteNumber, Number(marker.match(/#(\d+)/)?.[1] ?? 0));
				}
				setTextNow(saved.text);
				setImagesNow(saved.images);
				setFilesNow(saved.files ?? []);
			};
		});
	}

	function readImage(file: File): Promise<string> {
		return new Promise((resolve, reject) => {
			const reader = new FileReader();
			reader.onload = () => resolve(String(reader.result));
			reader.onerror = () => reject(reader.error ?? new Error("Could not read image"));
			reader.readAsDataURL(file);
		});
	}

	return {
		/** Finish the active save before a host releases this draft owner. */
		flush: flushActive,
		focusRequested,
		requestFocus: (session: string) => setFocusRequested(session),
		consumeFocus: () => setFocusRequested(null),
		text,
		set: setText,
		expandedText(): string {
			return text().replace(/\[Pasted text #\d+ \+\d+ words\]/g, (marker) => pastedText.get(marker) ?? marker);
		},
		stageTextPaste(value: string, start: number, end: number): number | null {
			const words = value.trim().split(/\s+/).filter(Boolean).length;
			if (words <= 200) return null;
			const marker = `[Pasted text #${++pasteNumber} +${words} words]`;
			pastedText.set(marker, value);
			setText((current) => current.slice(0, start) + marker + current.slice(end));
			return start + marker.length;
		},
		images,
		files,
		parked,
		storageError,
		activate(session: string): void {
			activated = true;
			if (session === activeSession) {
				if (!session && !parked()) hydrateParked(session, revision);
				if (!session && !text() && !images().length && !files().length) hydrateActive(session, revision);
				return;
			}
			if (activePersistTimer !== undefined) flushActive();
			const previousSession = activeSession;
			const previous = { text: text(), images: images(), files: files() };
			if (activeSession) drafts.set(activeSession, previous);
			const next = drafts.get(session) ?? (activeSession === "" && session ? previous : undefined);
			const nextParked = parkedDrafts.get(session) ?? (activeSession === "" && session ? parked() : null);
			activeSession = session;
			setTextNow(next?.text ?? "");
			setImagesNow(next?.images ?? []);
			setFilesNow(next?.files ?? []);
			setParked(nextParked);
			revision += 1;
			if (!nextParked) hydrateParked(session, revision);
			const nextHasContent = !!next && (!!next.text || next.images.length > 0 || next.files.length > 0);
			if (!nextHasContent) hydrateActive(session, revision);
			if (!previousSession && session && nextParked) {
				persistParked(session, nextParked);
				persistParked("", null);
			}
			// The first session takes over the draft typed before it started.
			if (!previousSession && session && nextHasContent) {
				writeActive(session, next);
				writeActive("", null);
			}
		},
		parkOrSwap(): void {
			const current = { text: text(), images: images(), files: files() };
			const previous = parked();
			if (!previous && !current.text.trim() && current.images.length === 0 && current.files.length === 0) return;
			setText(previous?.text ?? "");
			setImages(previous?.images ?? []);
			setFiles(previous?.files ?? []);
			setParked(
				previous && (current.text.trim() || current.images.length || current.files.length)
					? current
					: previous
						? null
						: current,
			);
			revision += 1;
			if (activeSession) {
				const saved = parked();
				if (saved) parkedDrafts.set(activeSession, saved);
				else parkedDrafts.delete(activeSession);
			}
			persistParked(activeSession, parked());
		},
		restoreAfterSend(): void {
			const saved = parked();
			this.clear();
			if (!saved) return;
			setText(saved.text);
			setImages(saved.images);
			setFiles(saved.files);
			setParked(null);
			setStorageError(false);
			parkedDrafts.delete(activeSession);
			persistParked(activeSession, null);
		},

		/** Async delivery and queue withdrawal retain the session that owned their text. */
		captureTarget() {
			const session = activeSession;
			const owns = this.captureOwnership();
			const active = () => activeSession === session || (!session && owns(activeSession));
			const read = (): DraftContent =>
				active()
					? { text: text(), images: images(), files: files() }
					: (drafts.get(session) ?? { text: "", images: [], files: [] });
			const write = (content: DraftContent) => {
				if (active()) {
					setText(content.text);
					setImages(content.images);
					setFiles(content.files);
				} else {
					drafts.set(session, content);
					if (activated) void writeActive(session, content);
				}
			};
			return {
				text: () => read().text,
				set: (value: string) => write({ ...read(), text: value }),
				complete: (submitted: string, sentImages: StagedImage[], sentFiles: StagedFile[]) => {
					const current = read();
					let next = {
						text: remainingDraft(current.text, submitted),
						images: current.images.filter((image) => !sentImages.includes(image)),
						files: current.files.filter((file) => !sentFiles.includes(file)),
					};
					const saved = active() ? parked() : parkedDrafts.get(session);
					if (!next.text && !next.images.length && !next.files.length && saved) {
						next = saved;
						if (active()) setParked(null);
						parkedDrafts.delete(active() ? activeSession : session);
						persistParked(active() ? activeSession : session, null);
					}
					write(next);
					return next.text;
				},
			};
		},

		/** Keep async startup bound to its draft, allowing the first session handoff. */
		captureOwnership(): (session: string) => boolean {
			const atRevision = revision;
			const session = activeSession;
			return (startedSession) =>
				revision === atRevision ||
				(!!startedSession && !session && revision === atRevision + 1 && activeSession === startedSession);
		},

		/** Validate bytes before FileReader expands them into base64. */
		async stageImage(file: File, supported: boolean): Promise<string | null> {
			const stagedAt = revision;
			if (!supported) return "This agent does not support images.";
			if (!IMAGE_TYPES.has(file.type)) return `Unsupported image type: ${file.type || "unknown"}.`;
			if (file.size > MAX_PASTED_IMAGE_BYTES) {
				return `Image is ${(file.size / (1024 * 1024)).toFixed(1)} MiB; the limit is ${MAX_PASTED_IMAGE_BYTES / (1024 * 1024)} MiB.`;
			}
			if (images().reduce((sum, image) => sum + image.size, pendingBytes) + file.size > MAX_PASTED_IMAGE_BYTES) {
				return `Image is ${(file.size / (1024 * 1024)).toFixed(1)} MiB; the total limit is ${MAX_PASTED_IMAGE_BYTES / (1024 * 1024)} MiB.`;
			}
			pendingBytes += file.size;
			try {
				const src = await readImage(file);
				if (stagedAt !== revision) return null;
				const data = src.slice(src.indexOf(",") + 1);
				setImages((current) => [
					...current,
					{ src, size: file.size, block: { type: "image", mimeType: file.type, data } },
				]);
				return null;
			} catch {
				return "Could not read image from clipboard.";
			} finally {
				pendingBytes -= file.size;
			}
		},

		removeImage(image: StagedImage): void {
			setImages((current) => current.filter((item) => item !== image));
		},

		stageFile(file: StagedFile): void {
			setFiles((current) => [...current, file]);
		},

		removeFile(file: StagedFile): void {
			setFiles((current) => current.filter((item) => item !== file));
		},

		/** Hand a document reference to its open session without losing another session’s draft. */
		insertReference(session: string, reference: string): void {
			this.activate(session);
			this.append(reference);
			this.requestFocus(session);
		},

		/** Add text to the draft and leave the cursor after it. */
		append(addition: string): void {
			const current = text();
			setText(current ? `${current.replace(/\s+$/, "")}\n\n${addition}` : addition);
		},

		clear(): void {
			revision += 1;
			for (const marker of text().match(/\[Pasted text #\d+ \+\d+ words\]/g) ?? []) pastedText.delete(marker);
			setText("");
			setImages([]);
			setFiles([]);
			drafts.delete(activeSession);
		},

		reset(): void {
			setFocusRequested(null);
			drafts.clear();
			parkedDrafts.clear();
			setParked(null);
			setStorageError(false);
			pastedText.clear();
			pasteNumber = 0;
			activeSession = "";
			activated = false;
			revision += 1;
			clearTimeout(activePersistTimer);
			activePersistTimer = undefined;
			pendingSaves.delete(flushActive);
			setTextNow("");
			setImagesNow([]);
			setFilesNow([]);
			void openPromptDraftDatabase().then((db) => {
				if (!db) return;
				db.transaction(PARKED_STORE, "readwrite").objectStore(PARKED_STORE).clear();
				db.transaction(ACTIVE_STORE, "readwrite").objectStore(ACTIVE_STORE).clear();
			});
		},
	};
}
