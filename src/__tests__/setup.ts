// DOM matchers (toBeInTheDocument, toHaveValue, ...) and their types for every test file.
import "@testing-library/jest-dom/vitest";
import { afterEach, vi } from "vitest";

// Every logger method this file mocks, so afterEach can clear what a test attached to them.
const loggerMocks = vi.hoisted((): Array<{ mockReset: () => unknown }> => []);

// Log-observing tests keep an explicit local mock; logger-store tests unmock this seam.
vi.mock("../stores/appLogger", async (importOriginal) => {
	const actual = await importOriginal<typeof import("../stores/appLogger")>();
	const method = () => {
		const fn = vi.fn();
		loggerMocks.push(fn);
		return fn;
	};
	return {
		...actual,
		appLogger: {
			...actual.appLogger,
			debug: method(),
			info: method(),
			warn: method(),
			error: method(),
			diag: { debug: method(), info: method(), warn: method(), error: method() },
		},
	};
});

// restoreAllMocks does not undo mockImplementation on a vi.fn: a spy one test put on the logger
// (some assert inside it) would otherwise run in every later test of the file.
afterEach(() => {
	for (const fn of loggerMocks) fn.mockReset();
});

// Global test setup: signal to transport.ts/invoke.ts that we're in Tauri mode.
//
// `invoke` is stubbed rather than left absent. `isTauri()` only checks that the
// global exists, so an empty object routes every unmocked `rpc()` into
// @tauri-apps/api, which threw `__TAURI_INTERNALS__.invoke is not a function`
// as an UNHANDLED rejection: a component that fetches on mount (a
// `createResource` in a tab the test happens to open) poisoned the whole run
// with an error Vitest attributes to whichever file was executing, not to the
// component. Rejecting with a named error keeps the failure attached to the
// call that made it, and a resource fetcher stores it instead of escaping.
//
// A test that means to exercise a command mocks it — `src/__tests__/mocks/tauri`
// replaces the module. Reaching this stub means nothing was mocked, so it must
// never look like success: resolving would silently feed `undefined` to code
// expecting data.
//
// Event subscriptions are the exception. A dynamic `import("@tauri-apps/api/event")` loads the
// real module and bypasses the module mock, so a subscription started by one test and finished
// after it ends must still succeed instead of logging a late failure into a later test.
(globalThis as Record<string, unknown>).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
let callbackIds = 0;
(globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
	transformCallback: () => ++callbackIds,
	invoke: (cmd: string) =>
		cmd === "plugin:event|listen"
			? Promise.resolve(++callbackIds)
			: cmd === "plugin:event|unlisten"
				? Promise.resolve()
				: Promise.reject(new Error(`unmocked Tauri command "${cmd}" — mock it via src/__tests__/mocks/tauri`)),
};

// happy-dom may ship a Proxy-based localStorage missing .clear(),
// or Node may not provide localStorage at all (no --localstorage-file).
// Replace the entire global with a spec-compliant shim in either case.
if (typeof localStorage === "undefined" || typeof localStorage.clear !== "function") {
	const store = new Map<string, string>();
	const shim: Storage = {
		get length() {
			return store.size;
		},
		clear() {
			store.clear();
		},
		getItem(key: string) {
			return store.get(key) ?? null;
		},
		key(index: number) {
			return [...store.keys()][index] ?? null;
		},
		removeItem(key: string) {
			store.delete(key);
		},
		setItem(key: string, value: string) {
			store.set(key, String(value));
		},
	};
	Object.defineProperty(globalThis, "localStorage", { value: shim, writable: true, configurable: true });
}

// The mobile composer saves its draft per session id, and tests reuse ids such
// as "disposable": one test's typed text must not seed the next test's composer.
afterEach(() => {
	for (let i = localStorage.length - 1; i >= 0; i--) {
		const key = localStorage.key(i);
		if (key?.startsWith("tuic-mobile-dictation-partial:")) localStorage.removeItem(key);
	}
});

// happy-dom's EventSource and WebSocket open REAL TCP connections to the default
// origin (http://localhost:3000). Browser-mode code paths — invoke.ts ensureSse()
// and the transport WebSocket — then leak sockets that fail with ECONNREFUSED.
// With detectAsyncLeaks on, vitest blames a RANDOM later test, so the whole suite
// is flaky (a different victim each run). Replace both globals with inert stubs
// that never touch the network. Tests that exercise socket behaviour install their
// own mock (vi.stubGlobal / direct assignment), which takes precedence and
// restores back to these stubs afterwards.
class InertEventSource {
	static readonly CONNECTING = 0;
	static readonly OPEN = 1;
	static readonly CLOSED = 2;
	readonly CONNECTING = 0;
	readonly OPEN = 1;
	readonly CLOSED = 2;
	readyState = 1; // OPEN — never connects, but lets ensureSse() cache the instance
	url: string;
	withCredentials = false;
	onopen: ((ev: unknown) => void) | null = null;
	onmessage: ((ev: unknown) => void) | null = null;
	onerror: ((ev: unknown) => void) | null = null;
	constructor(url: string | URL) {
		this.url = String(url);
	}
	addEventListener(): void {}
	removeEventListener(): void {}
	dispatchEvent(): boolean {
		return false;
	}
	close(): void {
		this.readyState = 2;
	}
}
Object.defineProperty(globalThis, "EventSource", {
	value: InertEventSource,
	writable: true,
	configurable: true,
});

class InertWebSocket {
	static readonly CONNECTING = 0;
	static readonly OPEN = 1;
	static readonly CLOSING = 2;
	static readonly CLOSED = 3;
	readonly CONNECTING = 0;
	readonly OPEN = 1;
	readonly CLOSING = 2;
	readonly CLOSED = 3;
	readyState = 0; // CONNECTING — never opens, never leaks a real socket
	url: string;
	binaryType = "blob";
	onopen: ((ev: unknown) => void) | null = null;
	onmessage: ((ev: unknown) => void) | null = null;
	onerror: ((ev: unknown) => void) | null = null;
	onclose: ((ev: unknown) => void) | null = null;
	constructor(url: string | URL) {
		this.url = String(url);
	}
	addEventListener(): void {}
	removeEventListener(): void {}
	dispatchEvent(): boolean {
		return false;
	}
	send(): void {}
	close(): void {
		this.readyState = 3;
	}
}
Object.defineProperty(globalThis, "WebSocket", {
	value: InertWebSocket,
	writable: true,
	configurable: true,
});

// Unmocked browser-mode RPCs must fail locally instead of reaching
// happy-dom's default origin (http://localhost:3000). Tests that exercise
// HTTP install a response mock for the request they expect.
Object.defineProperty(globalThis, "fetch", {
	value: (input: RequestInfo | URL) => {
		throw new Error(`unmocked fetch in Vitest: ${String(input)}`);
	},
	writable: true,
	configurable: true,
});

// The DOM environment has no layout engine and ships no ResizeObserver. A no-op
// keeps components that observe their size mountable; a test that needs
// notifications stubs its own with vi.stubGlobal.
if (typeof ResizeObserver === "undefined") {
	(globalThis as Record<string, unknown>).ResizeObserver = class {
		observe(): void {}
		unobserve(): void {}
		disconnect(): void {}
	};
}
