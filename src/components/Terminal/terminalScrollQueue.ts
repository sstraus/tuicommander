/**
 * Serialize relative grid scrolls per session.
 *
 * `terminal_scroll` is an async backend command that applies its delta on a
 * blocking worker, so two calls in flight can apply in either order. Relative
 * deltas do not commute at the history bounds (at the top, +5 then -3 is not
 * -3 then +5), so a fast PageUp/PageDown or a snap to the bottom could land a
 * page off. Each step starts only after the previous step for the same session
 * has settled, so deltas apply in issue order. A failed step does not block the
 * next one; the returned promise still reports the failure to the caller.
 */
const tails = new Map<string, Promise<unknown>>();

export function queueTerminalScroll<T>(sessionId: string, step: () => Promise<T>): Promise<T> {
	const run = (tails.get(sessionId) ?? Promise.resolve()).then(step, step);
	const tail = run.catch(() => {});
	tails.set(sessionId, tail);
	void tail.then(() => {
		if (tails.get(sessionId) === tail) tails.delete(sessionId);
	});
	return run;
}
