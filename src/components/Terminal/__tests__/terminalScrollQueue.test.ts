import { describe, expect, it } from "vitest";
import { queueTerminalScroll } from "../terminalScrollQueue";

/**
 * A backend grid that applies a relative scroll when its worker finishes, after
 * a per-call latency, and clamps the display offset to [0, history] like the
 * real grid. Workers of two calls in flight finish in latency order, not in
 * issue order.
 */
function backend(history: number, start: number) {
	let offset = start;
	const scroll = (delta: number, latencyMs: number) =>
		new Promise<void>((resolve) =>
			setTimeout(() => {
				offset = Math.max(0, Math.min(history, offset + delta));
				resolve();
			}, latencyMs),
		);
	return { scroll, offset: () => offset };
}

describe("queueTerminalScroll", () => {
	// Catches: a slow first scroll applied after a fast second one; at the top of
	// history +5 then -3 must end 3 lines below the top, not at the top.
	it("applies relative scrolls of one session in issue order", async () => {
		const grid = backend(100, 100);
		const first = queueTerminalScroll("s1", () => grid.scroll(+5, 20));
		const second = queueTerminalScroll("s1", () => grid.scroll(-3, 0));
		await Promise.all([first, second]);
		expect(grid.offset()).toBe(97);
	});

	// Catches: a rejected scroll poisoning the chain so later scrolls never run,
	// or the rejection being swallowed before it reaches the caller.
	it("runs the next scroll after a failed one and reports the failure", async () => {
		const grid = backend(100, 50);
		const failed = queueTerminalScroll("s2", () => Promise.reject(new Error("gone")));
		const next = queueTerminalScroll("s2", () => grid.scroll(-10, 0));
		await expect(failed).rejects.toThrow("gone");
		await next;
		expect(grid.offset()).toBe(40);
	});

	// Catches: one global chain making a slow session delay every other session.
	it("does not hold one session's scroll behind another session", async () => {
		const slow = backend(100, 0);
		const fast = backend(100, 0);
		let fastDone = false;
		const slowScroll = queueTerminalScroll("slow", () => slow.scroll(+1, 50));
		await queueTerminalScroll("fast", () => fast.scroll(+1, 0)).then(() => {
			fastDone = true;
		});
		expect(fastDone).toBe(true);
		expect(slow.offset()).toBe(0);
		await slowScroll;
	});
});
