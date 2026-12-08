import { describe, expect, it } from "vitest";
import "./mocks/tauri";
import { describeUsageError } from "../features/agentUsage";
import { formatResetCompact } from "../features/claudeUsage";

const NOW = Date.UTC(2026, 5, 11, 12, 0, 0); // fixed reference instant

function isoIn(ms: number): string {
	return new Date(NOW + ms).toISOString();
}

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

describe("formatResetCompact", () => {
	it("returns days when more than a day remains", () => {
		expect(formatResetCompact(isoIn(3 * DAY + 5 * HOUR), NOW)).toBe("3d");
	});

	it("returns hours when less than a day remains", () => {
		expect(formatResetCompact(isoIn(5 * HOUR + 30 * 60_000), NOW)).toBe("5h");
	});

	it("returns minutes when less than an hour remains", () => {
		expect(formatResetCompact(isoIn(12 * 60_000), NOW)).toBe("12m");
	});

	it("returns null for a past or null reset", () => {
		expect(formatResetCompact(isoIn(-HOUR), NOW)).toBeNull();
		expect(formatResetCompact(null, NOW)).toBeNull();
		expect(formatResetCompact("not-a-date", NOW)).toBeNull();
	});
});

describe("describeUsageError (claude)", () => {
	// poll() calls String(err) before passing the result here (err may be an Error
	// thrown locally, or a plain string — Tauri command rejections arrive as strings).
	it("recognizes a missing OAuth token", () => {
		expect(describeUsageError(String(new Error("No Claude OAuth token found")), "No Claude OAuth token")).toBe(
			"no token",
		);
	});

	it("recognizes 401/403 as an expired token", () => {
		expect(describeUsageError(String(new Error("API returned 401: unauthorized")), "No Claude OAuth token")).toBe(
			"token expired",
		);
		expect(describeUsageError(String(new Error("API returned 403: forbidden")), "No Claude OAuth token")).toBe(
			"token expired",
		);
	});

	it("recognizes a parse failure as an API shape change", () => {
		expect(
			describeUsageError(String(new Error("Failed to parse API response: unexpected EOF")), "No Claude OAuth token"),
		).toBe("API changed");
	});

	it("falls back to 'offline' for anything else", () => {
		expect(describeUsageError(String(new Error("API request failed: network error")), "No Claude OAuth token")).toBe(
			"offline",
		);
		expect(describeUsageError("Rate limited — waiting for backoff to expire", "No Claude OAuth token")).toBe("offline");
	});
});
