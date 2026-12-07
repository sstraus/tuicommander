import { afterEach, describe, expect, it } from "vitest";
import { setPerfDebug } from "../../utils/perfDebug";
import { frameDecodeStats, recordFrameTiming, resetFrameDecodeStats } from "./frameDecodeStats";

describe("frameDecodeStats", () => {
	afterEach(() => {
		resetFrameDecodeStats();
		setPerfDebug(false);
	});

	it("computes nearest-rank p95 over 100 samples", () => {
		setPerfDebug(true);
		for (let i = 1; i <= 100; i++) recordFrameTiming(i, i / 10);
		expect(frameDecodeStats()).toMatchObject({ n: 100, decodeP50: 50, decodeP95: 95, drawP95: 9.5 });
	});

	it("records nothing while perfDebug is off", () => {
		setPerfDebug(false);
		recordFrameTiming(5, 1);
		expect(frameDecodeStats().n).toBe(0);
	});
});
