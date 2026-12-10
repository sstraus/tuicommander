import { expect, it, vi } from "vitest";

const handlers = new Map<string, (event: { payload: unknown }) => void>();
const invoke = vi.fn(async (command: string): Promise<unknown> => (command === "get_provider_quotas" ? [] : null));
vi.mock("../../invoke", () => ({
	invoke: (...args: [string]) => invoke(...args),
	listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
		handlers.set(name, handler);
		return () => handlers.delete(name);
	},
}));

// Catches: the overview order ignoring the in-use account or the tightest window, a passed reset counted
// as the tightest window, status-only accounts mixed in, or "Account N" swapping when the sort changes.
it("overview_sorts_in_use_then_tightest_window_then_status_only_with_stable_account_numbers", async () => {
	const { providerQuotaStore } = await import("../../stores/providerQuota");
	const now = Date.parse("2026-12-09T16:31:00Z");
	const at = (hours: number) => new Date(now + hours * 3_600_000).toISOString();
	const view = (name: string, windows: [number, string | null][], connection: string | null = null) => ({
		key: { owner: "ego", provider: "anthropic", credential: `/${name}`, connection },
		session_ids: [name],
		state: "fresh",
		snapshot: {
			windows: windows.map(([used, resets_at]) => ({
				kind: "weekly",
				label: "7d",
				used_percent: used,
				resets_at,
				window_seconds: null,
				model: null,
			})),
			plan: null,
			credits: null,
			account: null,
			observed_at_ms: now,
			source: "passive",
		},
	});
	const status = { ...view("status", []), snapshot: null, state: "auth_invalid" };
	invoke.mockResolvedValueOnce([
		status,
		view("roomy", [[10, at(2)]], "conn_a"),
		view("passed", [
			[99, at(-11)],
			[50, at(30)],
		]),
		view("tight-late", [[88, at(30)]], "conn_b"),
		view("tight-soon", [[88, at(1)]]),
		view("active", [[0, at(5)]]),
	]);
	await providerQuotaStore.start();
	const rows = providerQuotaStore.overview("active", "ego", now);
	expect(rows.map(({ view }) => view.key.credential)).toEqual([
		"/active",
		"/tight-soon",
		"/tight-late",
		"/passed",
		"/roomy",
		"/status",
	]);
	// Numbered in registry order, so the tighter conn_b does not take "Account 1" from conn_a.
	expect(Object.fromEntries(rows.map((row) => [row.view.key.credential, row.accountNumber]))).toMatchObject({
		"/roomy": 1,
		"/tight-late": 2,
	});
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
	expect(invoke).not.toHaveBeenCalled();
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
	handlers.get("provider-quota-changed")?.({ payload: pushed });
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
	handlers.get("provider-quota-changed")?.({ payload: pushed });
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
	await providerQuotaStore.refresh("requested");
	expect(providerQuotaStore.view("requested")).toEqual(initial);
	providerQuotaStore.stop();
});
