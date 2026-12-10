import { render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QuotaRow, QuotaView } from "../../stores/providerQuota";

const rows: QuotaRow[] = [];
vi.mock("../../stores/providerQuota", async (original) => ({
	...(await original<typeof import("../../stores/providerQuota")>()),
	providerQuotaStore: { overview: () => rows },
}));

const { QuotaOverview } = await import("../../components/StatusBar/QuotaOverview");

const NOW = Date.parse("2026-12-09T16:31:00Z");
const HOUR = 3_600_000;

function account(windows: [string, number, number | null][], patch: Partial<QuotaView> = {}): QuotaRow {
	return {
		active: false,
		view: {
			key: { owner: "claude-code", provider: "anthropic", credential: "/home/.claude" },
			state: "fresh",
			snapshot: {
				windows: windows.map(([label, used, resetIn]) => ({
					kind: "other",
					label,
					used_percent: used,
					resets_at: resetIn === null ? null : new Date(NOW + resetIn).toISOString(),
					window_seconds: null,
					model: null,
				})),
				plan: null,
				credits: null,
				account: null,
				observed_at_ms: NOW - 12 * HOUR,
				source: "passive",
			},
			...patch,
		},
	};
}

const windowText = (container: HTMLElement) =>
	[...container.querySelectorAll(".quotaWindow")].map((row) =>
		[...row.children].map((cell) => cell.textContent?.trim()).join("|"),
	);

describe("QuotaOverview", () => {
	beforeEach(() => {
		vi.useFakeTimers({ now: NOW });
		rows.length = 0;
	});
	afterEach(() => vi.useRealTimers());

	// Catches: a window whose reset already passed still showing the old "99%" as if it were current.
	it("shows a dash and the reset age for a window whose reset passed, never the stale percentage", () => {
		rows.push(
			account(
				[
					["5h", 1, -11 * HOUR],
					["7d", 35, 3 * 24 * HOUR + 23 * HOUR],
				],
				{ state: "stale" },
			),
		);
		const { container } = render(() => <QuotaOverview panelRef={() => {}} />);
		expect(windowText(container)).toEqual(["5h||—|reset 11h ago", "7d||65%|in 3d 23h"]);
		expect(container.textContent).not.toContain("99%");
		expect(container.querySelector(".quotaWindow")?.getAttribute("data-level")).toBe("unknown");
		expect(container.textContent).toContain("Stale · 12h");
	});

	// Catches: the relative reset time frozen at the moment the popover opened.
	it("advances the time left while the popover stays open", () => {
		rows.push(account([["5h", 10, 61 * 60_000]]));
		const { container } = render(() => <QuotaOverview panelRef={() => {}} />);
		expect(windowText(container)).toEqual(["5h||90%|in 1h 1m"]);
		vi.advanceTimersByTime(2 * 60_000);
		expect(windowText(container)).toEqual(["5h||90%|in 59m"]);
	});

	// Catches: raw provider credits ("6376.6188620000"), NaN for a non-numeric value, or the removed
	// "Balance not reported" line returning on an account without credits.
	it("formats numeric credits with two decimals, keeps a non-numeric value and omits absent credits", () => {
		const numeric = account([["7d", 100, HOUR]]);
		numeric.view.snapshot!.credits = "6376.6188620000";
		const text = account([["7d", 0, HOUR]]);
		text.view.snapshot!.credits = "unlimited";
		const none = account([["7d", 0, HOUR]]);
		rows.push(numeric, text, none);
		const { container } = render(() => <QuotaOverview panelRef={() => {}} />);
		const amounts = [...container.querySelectorAll(".quotaAccount")].map(
			(card) => card.querySelector(".quotaAmount strong")?.textContent ?? null,
		);
		expect(amounts).toEqual([(6376.62).toLocaleString(undefined, { minimumFractionDigits: 2 }), "unlimited", null]);
		expect(amounts[0]).toMatch(/^6\D?376\D62$/);
		expect(container.textContent).not.toContain("Balance not reported");
		expect(container.textContent).not.toContain("NaN");
	});

	// Catches: a status-only account rendered as a full card with empty windows.
	it("renders an account without a snapshot as a single status line", () => {
		rows.push(account([], { snapshot: null, state: "auth_invalid" }));
		const { container } = render(() => <QuotaOverview panelRef={() => {}} />);
		expect(container.querySelector(".quotaAccount")).toBeNull();
		expect(container.querySelector(".quotaStatus")?.textContent).toContain("Sign-in needs attention");
	});
});
