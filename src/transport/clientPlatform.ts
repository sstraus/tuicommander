/**
 * What the shared client code needs from the program that hosts it.
 *
 * The default is the page (`browserPlatform`). A host without a page calls
 * `setClientPlatform` before it loads any other shared module: `dictation` and
 * `mcpPopup` subscribe to events while they load, so a later call is too late.
 *
 * The transport files, `acpStream` and `aiChatTabs` read the page only through
 * this port. Other shared stores still read `localStorage` directly.
 * `scripts/check-client-core.mjs` type-checks the transport files without the DOM
 * library. It only loads the stores, so it does not see a read inside a function.
 */

import { browserPlatform } from "./browserPlatform";

/** The part of `EventSource` that the shared event stream uses. */
export interface EventStream {
	readonly readyState: number;
	onopen: ((event: never) => void) | null;
	onerror: ((event: never) => void) | null;
	addEventListener(type: string, listener: (event: { data: string }) => void): void;
	close(): void;
}

/** `EventSource.CLOSED`: the stream is over and does not reconnect by itself. */
export const EVENT_STREAM_CLOSED = 2;

export interface ClientPlatform {
	/** Origin of the TUICommander instance that this client talks to, without a trailing slash. */
	baseUrl(): string;
	openEvents(url: string): EventStream;
	/** Small values that survive a restart. Never credentials. Both calls may throw. */
	storage: { getItem(key: string): string | null; setItem(key: string, value: string): void };
	/** Report a stored value that another window of this client changed. */
	onStorageChange(key: string, changed: () => void): void;
}

let current: ClientPlatform = browserPlatform;

export function setClientPlatform(platform: ClientPlatform): void {
	current = platform;
}

export function clientPlatform(): ClientPlatform {
	return current;
}

/** WebSocket origin of a remote connection, or of this client's own instance. */
export function socketBaseUrl(baseUrl = current.baseUrl()): string {
	return baseUrl.replace(/^http/, "ws");
}
