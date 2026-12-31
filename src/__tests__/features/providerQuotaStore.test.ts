import { expect, it, vi } from "vitest";
import type { QuotaWindowReading } from "../../stores/providerQuota";

const handlers = new Map<string, (event: { payload: unknown }) => void>();
const invoke = vi.fn(async (command: string): Promise<unknown> => (command === "get_provider_quotas" ? [] : null));
vi.mock("../../invoke", () => ({
	invoke: (...args: [string]) => invoke(...args),
	listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
		handlers.set(name, handler);
		return () => handlers.delete(name);
	},
}));

// N2: canonical grouping and stable numbers come from the backend, not balances.
it("overview_preserves_alias_bindings_and_owner_account_numbers", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const codex = {
		key: { owner: "codex-cli", provider: "openai-codex", credential: "/codex" },
		session_ids: ["terminal"],
		state: "auth_invalid",
		snapshot: null,
	};
	const ego = {
		key: { owner: "ego", provider: "openai", credential: "/ego", connection: "account-a" },
		session_ids: [],
		state: "unavailable",
		snapshot: null,
	};
	const other = { ...ego, key: { ...ego.key, connection: "account-b" }, account_number: 4, used_this_launch: false };
	const merged = { ...ego, aliases: [codex, ego], account_number: 2, used_this_launch: true };
	invoke.mockResolvedValueOnce([other, merged]);
	await providerQuotaStore.start();
	expect(
		providerQuotaStore
			.overview("terminal", "codex")
			.map(({ view, active, accountNumber }) => [view.key.connection, active, accountNumber]),
	).toEqual([
		["account-a", true, 2],
		["account-b", false, 4],
	]);
	expect(providerQuotaStore.view("terminal")).toEqual(codex);
	providerQuotaStore.stop();
});

// Catches F3: the popover followed backend key order, so the in-use account
// could sit below others and the tightest quota was not on top (mock A order).
it("overview_puts_in_use_account_first_then_tightest_window_then_status_only", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const now = Date.parse("2026-12-20T10:00:00Z");
	const reading = (usedPercent: number) => ({
		windows: [
			{
				kind: "session",
				label: "5h",
				used_percent: usedPercent,
				resets_at: "2026-12-20T12:00:00Z",
				window_seconds: 18_000,
				model: null,
			},
		],
		plan: null,
		credits: null,
		account: null,
		observed_at_ms: now,
		source: "active",
	});
	const view = (credential: string, snapshot: ReturnType<typeof reading> | null, sessionIds: string[] = []) => ({
		key: { owner: "claude-code", provider: "anthropic", credential },
		session_ids: sessionIds,
		state: snapshot ? "fresh" : "unavailable",
		snapshot,
	});
	invoke.mockResolvedValueOnce([
		view("/status-only", null),
		view("/roomy", reading(30)),
		view("/tight", reading(90)),
		view("/in-use", null, ["terminal"]),
	]);
	await providerQuotaStore.start();
	expect(
		providerQuotaStore.overview("terminal", "claude", now).map(({ view, active }) => [view.key.credential, active]),
	).toEqual([
		["/in-use", true],
		["/tight", false],
		["/roomy", false],
		["/status-only", false],
	]);
	providerQuotaStore.stop();
});

// Catches a binding created after startup remaining invisible until a session is queried.
it("binding_event_updates_store_without_a_get", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	await providerQuotaStore.start();
	invoke.mockClear();
	const key = { owner: "claude-code", provider: "anthropic", credential: "/profile", profile: null };
	handlers.get("provider-quota-binding-changed")?.({ payload: { session_id: "one", key } });
	expect(providerQuotaStore.binding("one")).toEqual(key);
	providerQuotaStore.stop();
});

// Catches a dashboard without a session silently choosing one of two accounts.
it("owner_selection_refuses_ambiguous_subscriptions", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	invoke.mockResolvedValueOnce(
		["one", "two"].map((id) => ({
			key: { owner: "codex-cli", provider: "openai-codex", credential: `/${id}` },
			session_ids: [id],
			state: "unavailable",
			snapshot: null,
		})),
	);
	await providerQuotaStore.start();
	expect(providerQuotaStore.binding("one")?.credential).toBe("/one");
	expect(providerQuotaStore.forOwner("codex-cli")).toBeNull();
	providerQuotaStore.stop();
});

// Catches named accounts sharing the frontend cache key despite distinct backend bindings.
it("same_vendor_named_accounts_and_legacy_keep_distinct_views", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const initial = [null, "account_a", "account_b", "anthropic"].map((connection, index) => ({
		key: { owner: "ego", provider: "anthropic", credential: "/shared", connection },
		session_ids: [`account-${index}`],
		state: "unavailable",
		snapshot: null,
	}));
	invoke.mockResolvedValueOnce(initial);
	await providerQuotaStore.start();
	for (let index = 0; index < initial.length; index++) {
		expect(providerQuotaStore.view(`account-${index}`)).toEqual(initial[index]);
	}
	const pushed = { ...initial[2], state: "auth_invalid" };
	handlers.get("provider-quota-changed")?.({ payload: initial.map((view, index) => (index === 2 ? pushed : view)) });
	expect(providerQuotaStore.view("account-2")).toEqual(pushed);
	for (const index of [0, 1, 3]) {
		expect(providerQuotaStore.view(`account-${index}`)).toEqual(initial[index]);
	}
	providerQuotaStore.stop();
});

// Catches a late explicit refresh replacing a newer registry push.
it("quota_push_wins_over_an_in_flight_refresh", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const key = { owner: "claude-code", provider: "anthropic", credential: "/refresh" };
	const initial = { key, session_ids: ["refresh"], snapshot: null, state: "unavailable" };
	invoke.mockResolvedValueOnce([initial]);
	await providerQuotaStore.start();
	let resolve!: (value: unknown) => void;
	invoke.mockImplementationOnce(
		() =>
			new Promise((done) => {
				resolve = done;
			}),
	);
	const pending = providerQuotaStore.refresh("refresh");
	const pushed = { ...initial, state: "auth_invalid" };
	handlers.get("provider-quota-changed")?.({ payload: [pushed] });
	invoke.mockResolvedValueOnce([pushed]);
	resolve(initial);
	await pending;
	expect(providerQuotaStore.view("refresh")).toEqual(pushed);
	providerQuotaStore.stop();
});

// Catches: a refresh response for another subscription being stored under the
// requested account's key, even when both accounts use the same provider.
it.each([
	{ owner: "ego", provider: "openai-codex", credential: "/other" },
	{ owner: "claude-code", provider: "anthropic", credential: "/other" },
])("refresh_does_not_alias_a_different_subscription_$owner_$provider", async (otherKey) => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const key = { owner: "claude-code", provider: "anthropic", credential: "/requested" };
	const initial = { key, session_ids: ["requested"], snapshot: null, state: "unavailable" };
	invoke.mockResolvedValueOnce([initial]);
	await providerQuotaStore.start();
	invoke.mockResolvedValueOnce({ ...initial, key: otherKey, state: "fresh" });
	await expect(providerQuotaStore.refresh("requested")).rejects.toThrow("Quota refresh returned another account");
	expect(providerQuotaStore.view("requested")).toEqual(initial);
	providerQuotaStore.stop();
});

// N2: both registry and session-usage backend windows must produce the same display state.
// Catches percent-only coloring and false pace alarms from incomplete window timing.
it("quota_window_pace_handles_thresholds_fallbacks_and_forecasts", async () => {
	const { quotaWindowPace } = await import("../../stores/providerQuota");
	const now = Date.parse("2026-12-22T08:00:00Z");
	const hour = 3_600_000;
	const window = (used: number, remainingHours: number | null, hours: number | null = 100): QuotaWindowReading => ({
		used_percent: used,
		resets_at: remainingHours === null ? null : new Date(now + remainingHours * hour).toISOString(),
		window_seconds: hours === null ? null : hours * 3600,
	});
	const cases: [string, QuotaWindowReading][] = [
		["approved green", window(13, 128, 168)],
		["approved near amber", window(32, 111, 168)],
		["exact sustainable pace", window(50, 50)],
		["little left but sustainable", window(80, 20)],
		["above sustainable pace", window(50.5, 50)],
		["exact amber ceiling", window(62.5, 50)],
		["above amber ceiling", window(63, 50)],
		["approved red forecast", window(55, 111, 168)],
		["empty", window(100, 50)],
		["no consumption", window(0, 50)],
		["first tenth", window(70, 91)],
		["empty in first tenth", window(100, 91)],
		["tenth boundary", window(20, 90)],
		["missing duration", window(70, 50, null)],
		["missing duration green", window(60, 50, null)],
		["zero duration", window(70, 50, 0)],
		["negative duration", window(70, 50, -100)],
		["nonfinite duration", window(70, 50, Number.POSITIVE_INFINITY)],
		["missing reset", window(70, null)],
		["invalid reset", { ...window(70, null), resets_at: "invalid" }],
		["before window starts", window(70, 101)],
		["reset reached", window(70, 0)],
		["reset passed", window(70, -1)],
		["invalid usage", window(Number.NaN, 50)],
	];
	const rounded = (value: number | null) => (value === null ? null : Number(value.toFixed(2)));
	expect(
		cases.map(([name, value]) => {
			const result = quotaWindowPace(value, now);
			return [
				name,
				result.left,
				result.level,
				rounded(result.idealLeft),
				rounded(result.pace),
				rounded(result.runsOutInMs === null ? null : result.runsOutInMs / hour),
				rounded(result.beforeResetMs === null ? null : result.beforeResetMs / hour),
			];
		}),
	).toEqual([
		["approved green", 87, "ok", 76.19, 0.55, null, null],
		["approved near amber", 68, "ok", 66.07, 0.94, null, null],
		["exact sustainable pace", 50, "ok", 50, 1, null, null],
		["little left but sustainable", 20, "ok", 20, 1, null, null],
		["above sustainable pace", 49.5, "low", 50, 1.01, 49.01, 0.99],
		["exact amber ceiling", 37.5, "low", 50, 1.25, 30, 20],
		["above amber ceiling", 37, "empty", 50, 1.26, 29.37, 20.63],
		["approved red forecast", 45, "empty", 66.07, 1.62, 46.64, 64.36],
		["empty", 0, "empty", 50, 2, 0, 50],
		["no consumption", 100, "ok", 50, 0, null, null],
		["first tenth", 30, "low", 91, null, null, null],
		["empty in first tenth", 0, "empty", 91, null, null, null],
		["tenth boundary", 80, "empty", 90, 2, 40, 50],
		["missing duration", 30, "low", null, null, null, null],
		["missing duration green", 40, "ok", null, null, null, null],
		["zero duration", 30, "low", null, null, null, null],
		["negative duration", 30, "low", null, null, null, null],
		["nonfinite duration", 30, "low", null, null, null, null],
		["missing reset", 30, "low", null, null, null, null],
		["invalid reset", 30, "low", null, null, null, null],
		["before window starts", 30, "low", 100, null, null, null],
		["reset reached", null, "unknown", null, null, null, null],
		["reset passed", null, "unknown", null, null, null, null],
		["invalid usage", null, "unknown", null, null, null, null],
	]);
});
