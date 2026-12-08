import { isPerfDebug } from "../../utils/perfDebug";

const MAX_SAMPLES = 2000;
const decodeMs: number[] = [];
const drawMs: number[] = [];

function push(buf: number[], v: number): void {
	buf.push(v);
	if (buf.length > MAX_SAMPLES) buf.shift();
}

/** Record one frame's decode and draw durations. No-op unless perfDebug is on. */
export function recordFrameTiming(decode: number, draw: number): void {
	if (!isPerfDebug()) return;
	push(decodeMs, decode);
	push(drawMs, draw);
}

function p95(values: readonly number[]): number {
	if (values.length === 0) return 0;
	const sorted = values.toSorted((a, b) => a - b);
	return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)];
}

/** Nearest-rank p50/p95 of the retained samples (milliseconds). */
export function frameDecodeStats(): {
	n: number;
	decodeP50: number;
	decodeP95: number;
	drawP50: number;
	drawP95: number;
} {
	const p50 = (v: readonly number[]) => (v.length ? v.toSorted((a, b) => a - b)[Math.ceil(v.length * 0.5) - 1] : 0);
	return {
		n: decodeMs.length,
		decodeP50: p50(decodeMs),
		decodeP95: p95(decodeMs),
		drawP50: p50(drawMs),
		drawP95: p95(drawMs),
	};
}

export function resetFrameDecodeStats(): void {
	decodeMs.length = 0;
	drawMs.length = 0;
}
