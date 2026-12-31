// Globals that a page and React Native both have. Do not add `window`,
// `document`, `location`, `localStorage` or `EventSource`: shared code gets
// those from src/transport/clientPlatform.ts.

declare function setTimeout(run: () => void, ms?: number): number;
declare function clearTimeout(timer: number | null | undefined): void;
declare const console: Record<"log" | "info" | "warn" | "error" | "debug", (...values: unknown[]) => void>;
declare var crypto: { randomUUID?: () => string } | undefined;

declare class URLSearchParams {
	constructor(init?: string | Record<string, string>);
	readonly size: number;
	set(name: string, value: string): void;
	append(name: string, value: string): void;
	toString(): string;
}
declare class TextEncoder {
	encode(text: string): Uint8Array;
}

interface AbortSignal {
	readonly aborted: boolean;
	throwIfAborted(): void;
}
interface RequestInit {
	method?: string;
	headers?: Record<string, string>;
	body?: string;
	signal?: AbortSignal | null;
}
interface Response {
	readonly ok: boolean;
	readonly status: number;
	readonly statusText: string;
	readonly headers: { get(name: string): string | null };
	json(): Promise<any>;
	text(): Promise<string>;
	arrayBuffer(): Promise<ArrayBuffer>;
}
declare function fetch(url: string, init?: RequestInit): Promise<Response>;

interface MessageEvent {
	readonly data: any;
}
interface CloseEvent {
	readonly code: number;
	readonly reason: string;
}
declare class WebSocket {
	static readonly OPEN: number;
	constructor(url: string, protocols?: string[]);
	readonly readyState: number;
	onopen: (() => void) | null;
	onerror: (() => void) | null;
	onclose: ((event: CloseEvent) => void) | null;
	onmessage: ((event: MessageEvent) => void) | null;
	send(data: string): void;
	close(): void;
}

interface ImportMeta {
	readonly env: { readonly DEV: boolean };
}
