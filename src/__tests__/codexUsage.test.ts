import { describe, expect, it } from "vitest";
import { describeUsageError, toUsageAgent } from "../features/agentUsage";
import { windowLabel } from "../features/codexUsage";
import { HttpRpcError } from "../transport";

describe("windowLabel", () => {
	it("names windows by duration because Codex does not label them", () => {
		expect(windowLabel(18_000)).toBe("5h");
		expect(windowLabel(604_800)).toBe("7d");
	});

	it("degrades to a marker rather than inventing a window", () => {
		expect(windowLabel(null)).toBe("?");
		expect(windowLabel(0)).toBe("?");
	});
});

describe("toUsageAgent", () => {
	it("accepts only the agents that expose a usage API", () => {
		expect(toUsageAgent("claude")).toBe("claude");
		expect(toUsageAgent("codex")).toBe("codex");
		expect(toUsageAgent("grok")).toBe("grok");
	});

	it("rejects agents without one, so the ticker keeps the last known agent", () => {
		expect(toUsageAgent("opencode")).toBeNull();
		expect(toUsageAgent("agy")).toBeNull();
		expect(toUsageAgent(null)).toBeNull();
		expect(toUsageAgent(undefined)).toBeNull();
	});
});

describe("describeUsageError", () => {
	// Catches: Codex registry cooldown errors falling through to offline.
	it("shows the Codex retry time across native and HTTP errors", () => {
		for (const error of [
			"Codex usage rate-limited, retry 20:56",
			new Error("Codex usage rate-limited, retry 20:56"),
			new HttpRpcError("get_codex_usage_api", 500, JSON.stringify({ error: "Codex usage rate-limited, retry 20:56" })),
		]) {
			expect(describeUsageError(error, "not logged in")).toBe("rate-limited, retry 20:56");
		}
	});

	it("separates a missing token from an expired one", () => {
		expect(describeUsageError("No Codex credentials at /x: nope", "No Codex OAuth token")).toBe("no token");
		expect(describeUsageError("Codex usage returned 401: {}", "No Codex OAuth token")).toBe("token expired");
	});

	it("names a moved endpoint, the failure mode an internal API invites", () => {
		expect(describeUsageError("Codex usage returned 404: {}", "No Codex OAuth token")).toBe("API moved");
	});

	it("surfaces a removed provider method as an API change", () => {
		expect(describeUsageError("Codex usage failed: Method not found", "not logged in")).toBe("API changed");
	});

	it("falls back to offline for anything unrecognised", () => {
		expect(describeUsageError("dns failure", "No Codex OAuth token")).toBe("offline");
	});
});
