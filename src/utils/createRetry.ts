const FIRST_DELAY_MS = 1000;
const MAX_DELAY_MS = 10_000;

/** One rule for a read or a connection that failed: try again later, slower after each
 *  failure. `stop` after a success or when the owner goes away. */
export function createRetry(run: () => void): { failed: () => void; stop: () => void } {
	let failures = 0;
	let timer: ReturnType<typeof setTimeout> | undefined;
	return {
		failed(): void {
			clearTimeout(timer);
			timer = setTimeout(run, Math.min(FIRST_DELAY_MS * 2 ** failures++, MAX_DELAY_MS));
		},
		stop(): void {
			clearTimeout(timer);
			failures = 0;
		},
	};
}
