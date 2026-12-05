/**
 * Frame and page-event streams of a Browser tab on whichever transport this
 * host has: the desktop Tauri `Channel` + `listen("browser-tab")`, or the
 * `/browser/{tab}/stream` WebSocket + the shared SSE stream. The backend runs
 * the screencast only while a consumer is attached, so the last unsubscribe
 * must really detach (`browser_unsubscribe` on desktop, a closed socket in the
 * browser).
 */
import { appLogger } from "../../stores/appLogger";
import { DEDICATED_WS_COMMANDS, isTauri, subscribeEvents as subscribeAppEvents } from "../../transport";
import type { BrowserEvent, BrowserFrame } from "./browserClient";

/** Header: `seq`, `width`, `height` as three little-endian u32, then the JPEG. */
export const FRAME_HEADER_BYTES = 12;

export function parseFrame(buffer: ArrayBuffer): BrowserFrame | undefined {
	if (buffer.byteLength <= FRAME_HEADER_BYTES) return undefined;
	const view = new DataView(buffer);
	return {
		seq: view.getUint32(0, true),
		width: view.getUint32(4, true),
		height: view.getUint32(8, true),
		bytes: new Uint8Array(buffer, FRAME_HEADER_BYTES),
	};
}

interface Shared {
	listeners: Set<(frame: BrowserFrame) => void>;
	close: () => void;
}

const streams = new Map<string, Shared>();

async function openChannel(tabId: string, onFrame: (frame: BrowserFrame) => void): Promise<() => void> {
	const { invoke, Channel } = await import("@tauri-apps/api/core");
	const channel = new Channel<ArrayBuffer | number[]>();
	let closed = false;
	channel.onmessage = (message) => {
		if (closed) return;
		const buffer = message instanceof ArrayBuffer ? message : new Uint8Array(message).buffer;
		const frame = parseFrame(buffer);
		if (frame) onFrame(frame);
	};
	await invoke("browser_stream", { tabId, onFrame: channel });
	return () => {
		closed = true;
		invoke("browser_unsubscribe", { tabId }).catch(() => {});
	};
}

function openSocket(tabId: string, onFrame: (frame: BrowserFrame) => void): () => void {
	const path = DEDICATED_WS_COMMANDS.get("browser_stream")?.({ tabId });
	if (!path) throw new Error("browser_stream has no WebSocket path");
	const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
	const socket = new WebSocket(`${protocol}//${window.location.host}${path}`);
	socket.binaryType = "arraybuffer";
	socket.onmessage = (event) => {
		if (!(event.data instanceof ArrayBuffer)) return;
		const frame = parseFrame(event.data);
		if (frame) onFrame(frame);
	};
	return () => socket.close();
}

/**
 * Subscribe to screencast frames. The first subscriber starts the stream, the
 * last unsubscribe stops it; subscribing again resumes with one fresh frame.
 */
export function subscribeFrames(tabId: string, cb: (frame: BrowserFrame) => void): () => void {
	let shared = streams.get(tabId);
	if (!shared) {
		const listeners = new Set<(frame: BrowserFrame) => void>();
		const fanOut = (frame: BrowserFrame) => listeners.forEach((listener) => listener(frame));
		let release: (() => void) | undefined;
		let stopped = false;
		const opened = isTauri() ? openChannel(tabId, fanOut) : Promise.resolve(openSocket(tabId, fanOut));
		opened.then(
			(close) => {
				release = close;
				if (stopped) close();
			},
			(error) => appLogger.warn("app", "browser: frame stream failed to open", error),
		);
		shared = {
			listeners,
			close: () => {
				stopped = true;
				release?.();
			},
		};
		streams.set(tabId, shared);
	}
	const current = shared;
	current.listeners.add(cb);
	return () => {
		current.listeners.delete(cb);
		if (current.listeners.size === 0 && streams.get(tabId) === current) {
			streams.delete(tabId);
			current.close();
		}
	};
}

/** Subscribe to the page events of one tab (`browser-tab` on desktop and SSE). */
export function subscribeEvents(tabId: string, cb: (event: BrowserEvent) => void): () => void {
	let stop: (() => void) | undefined;
	let disposed = false;
	subscribeAppEvents({
		"browser-tab": (payload) => {
			const body = payload as { tabId: string; event: BrowserEvent };
			if (body.tabId === tabId) cb(body.event);
		},
	}).then(
		(unsubscribe) => {
			stop = unsubscribe;
			if (disposed) unsubscribe();
		},
		(error) => appLogger.warn("app", "browser: event stream failed to open", error),
	);
	return () => {
		disposed = true;
		stop?.();
	};
}
