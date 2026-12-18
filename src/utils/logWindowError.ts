import { appLogger } from "../stores/appLogger";

/** Shared by desktop and mobile so browser delivery notices keep the same severity. */
export function logWindowError(event: ErrorEvent): void {
	const location = {
		filename: event.filename,
		lineno: event.lineno,
		colno: event.colno,
	};
	// The browser's resize-loop delivery notice has no thrown error object.
	if (
		event.message === "ResizeObserver loop completed with undelivered notifications." &&
		(event.error === null || event.error === undefined)
	) {
		appLogger.warn("app", event.message, location);
		return;
	}
	appLogger.error("app", `Uncaught: ${event.message}`, location);
}
