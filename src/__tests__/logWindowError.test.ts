import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.unmock("../stores/appLogger");

import { appLogger } from "../stores/appLogger";
import { logWindowError } from "../utils/logWindowError";
import { registerVoidTauriCommands } from "./mocks/tauri";

// Browser notice text recorded in the December 10 app report, not a thrown exception.
const notice = "ResizeObserver loop completed with undelivered notifications.";

describe("window error logging", () => {
	beforeEach(() => {
		registerVoidTauriCommands("push_log", "clear_logs");
		vi.spyOn(console, "warn").mockImplementation(() => {});
		vi.spyOn(console, "error").mockImplementation(() => {});
		appLogger.clear();
		window.addEventListener("error", logWindowError);
	});

	afterEach(() => {
		window.removeEventListener("error", logWindowError);
		vi.restoreAllMocks();
	});

	it.each([
		{ message: notice, error: null, level: "warn", logged: notice },
		{
			message: "ReferenceError: missing is not defined",
			error: new ReferenceError("missing"),
			level: "error",
			logged: "Uncaught: ReferenceError: missing is not defined",
		},
		{ message: "Script error.", error: null, level: "error", logged: "Uncaught: Script error." },
		{ message: notice, error: new Error(notice), level: "error", logged: `Uncaught: ${notice}` },
		{ message: `Failure: ${notice}`, error: null, level: "error", logged: `Uncaught: Failure: ${notice}` },
	])("keeps $message at $level without hiding thrown errors", ({ message, error, level, logged }) => {
		// Catches: the browser notice raising an error badge, or a broad filter hiding genuine failures.
		window.dispatchEvent(
			new ErrorEvent("error", { message, error, filename: "tauri://localhost/", lineno: 0, colno: 0 }),
		);
		expect(level === "warn" ? console.warn : console.error).toHaveBeenCalledExactlyOnceWith("[app]", logged);
		expect(level === "warn" ? console.error : console.warn).not.toHaveBeenCalled();
		expect(appLogger.getEntries()).toEqual([
			expect.objectContaining({
				level,
				source: "app",
				message: logged,
				data: { filename: "tauri://localhost/", lineno: 0, colno: 0 },
			}),
		]);
	});
});
