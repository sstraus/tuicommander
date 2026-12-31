import { HttpRpcError } from "../../transport";

const BACKOFF_MS = [500, 1000];
const MAX_ATTEMPTS = 3;

function delay(ms: number): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * Retry a write operation up to MAX_ATTEMPTS times with exponential backoff.
 * First attempt is immediate. Subsequent attempts wait BACKOFF_MS[i-1].
 * A refusal of the host (409) is an answer, not a lost write: it is not retried.
 */
export async function retryWrite(fn: () => Promise<void>): Promise<void> {
	for (let attempt = 0; attempt < MAX_ATTEMPTS; attempt++) {
		try {
			await fn();
			return;
		} catch (err) {
			if (attempt === MAX_ATTEMPTS - 1 || (err instanceof HttpRpcError && err.status === 409)) throw err;
			await delay(BACKOFF_MS[attempt] ?? BACKOFF_MS.at(-1)!);
		}
	}
}
