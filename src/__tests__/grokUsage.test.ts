import { describe, expect, it } from "vitest";
import { grokPeriodLabel } from "../features/grokUsage";

describe("Grok usage", () => {
	it("formats the provider period without inventing a window", () => {
		expect(grokPeriodLabel("USAGE_PERIOD_TYPE_WEEKLY")).toBe("weekly");
	});
});
