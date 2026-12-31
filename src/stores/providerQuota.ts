import { createSignal } from "solid-js";
import { invoke, listen } from "../invoke";

export interface SubscriptionKey {
	owner: string;
	provider: string;
	credential: string;
	profile?: string | null;
	connection?: string | null;
}
export interface QuotaWindow {
	kind: string;
	label: string;
	used_percent: number;
	resets_at: string | null;
	window_seconds: number | null;
	model: string | null;
}
export interface QuotaView {
	key: SubscriptionKey;
	retry_warning?: boolean;
	session_ids?: string[];
	used_this_launch?: boolean;
	account_number?: number | null;
	last_attempt_ms?: number | null;
	retry_at_ms?: number | null;
	fresh_until_ms?: number | null;
	reason_code?: string | null;
	aliases?: QuotaView[];
	snapshot: {
		detail?: { provider: "claude" | "codex" | "grok"; observed_at_ms: number; response: unknown };
		windows: QuotaWindow[];
		plan: string | null;
		credits: string | null;
		account: string | null;
		observed_at_ms: number;
		source: string;
	} | null;
	state: "fresh" | "stale" | "unavailable" | "auth_invalid" | "backoff" | "contract_error";
	reason?: string;
	until_ms?: number;
	message?: string;
}
export interface QuotaRow {
	view: QuotaView;
	active: boolean;
	/** Stable provider-local account number, supplied by the credential owner. */
	accountNumber?: number;
}

/**
 * Percent left in a window, or null once its reset time has passed: the reported
 * usage then describes a period that is over.
 */
export function quotaWindowLeft(window: Pick<QuotaWindow, "used_percent" | "resets_at">, now: number): number | null {
	const reset = window.resets_at ? Date.parse(window.resets_at) : Number.NaN;
	if (!Number.isFinite(now) || !Number.isFinite(window.used_percent) || reset <= now) return null;
	return Math.max(0, Math.min(100, 100 - window.used_percent));
}

export type QuotaWindowReading = Pick<QuotaWindow, "used_percent" | "resets_at" | "window_seconds">;

export interface QuotaPace {
	left: number | null;
	level: "ok" | "low" | "empty" | "unknown";
	idealLeft: number | null;
	pace: number | null;
	runsOutInMs: number | null;
	beforeResetMs: number | null;
}

/** Shared display rule for registry and session-usage windows on desktop and phone. */
export function quotaWindowPace(window: QuotaWindowReading, now: number): QuotaPace {
	const reset = window.resets_at ? Date.parse(window.resets_at) : Number.NaN;
	const unknown: QuotaPace = {
		left: null,
		level: "unknown",
		idealLeft: null,
		pace: null,
		runsOutInMs: null,
		beforeResetMs: null,
	};
	const left = quotaWindowLeft(window, now);
	if (left === null) return unknown;
	const result: QuotaPace = { ...unknown, left, level: left <= 0 ? "empty" : left <= 30 ? "low" : "ok" };
	const windowMs = (window.window_seconds ?? 0) * 1000;
	if (!Number.isFinite(reset) || !Number.isFinite(windowMs) || windowMs <= 0) return result;
	const remainingMs = reset - now;
	const elapsedMs = windowMs - remainingMs;
	result.idealLeft = Math.min(100, (100 * remainingMs) / windowMs);
	// Before the first tenth has elapsed, the old percent-left rule is more stable.
	if (elapsedMs < windowMs / 10) return result;
	result.pace = (100 - left) / 100 / (elapsedMs / windowMs);
	result.level = left <= 0 || result.pace > 1.25 ? "empty" : result.pace > 1 ? "low" : "ok";
	if (result.pace > 1) {
		result.runsOutInMs = (elapsedMs * left) / (100 - left);
		result.beforeResetMs = remainingMs - result.runsOutInMs;
	}
	return result;
}

/** Lowest percent left, then soonest reset, over the windows still in their period. */
function tightest(view: QuotaView, now: number): [number, number] {
	let best: [number, number] = [Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY];
	for (const window of view.snapshot?.windows ?? []) {
		const left = quotaWindowLeft(window, now);
		if (left === null) continue;
		const parsed = window.resets_at ? Date.parse(window.resets_at) : Number.NaN;
		const reset = Number.isFinite(parsed) ? parsed : Number.POSITIVE_INFINITY;
		if (left < best[0] || (left === best[0] && reset < best[1])) best = [left, reset];
	}
	return best;
}

interface BindingChange {
	session_id: string;
	key: SubscriptionKey | null;
}
const keyId = (key: SubscriptionKey) =>
	JSON.stringify([key.owner, key.provider, key.credential, key.profile ?? null, key.connection ?? null]);
const [views, setViews] = createSignal<Record<string, QuotaView>>({});
const [bindings, setBindings] = createSignal<Record<string, SubscriptionKey | null>>({});
let unlisten: (() => void)[] = [];
let starting: Promise<void> | null = null;
let epoch = 0;
const [accounts, setAccounts] = createSignal<QuotaView[]>([]);
let inventoryVersion = 0;
let bindingVersions = new Map<string, number>();

function replaceInventory(inventory: QuotaView[]): void {
	setAccounts(inventory);
	const sources: Record<string, QuotaView> = {};
	for (const account of inventory) for (const alias of account.aliases ?? [account]) sources[keyId(alias.key)] = alias;
	setViews(sources);
}

export const providerQuotaStore = {
	/**
	 * Account identity comes from Rust. One row per account: the in-use account
	 * first, then accounts with data by their tightest window, then status-only
	 * accounts in canonical order. The sort is stable.
	 */
	overview(sessionId?: string, agent?: string, now = Date.now()): QuotaRow[] {
		const active = sessionId && agent ? this.viewForAgent(sessionId, agent)?.key : null;
		const activeId = active && keyId(active);
		const rows = accounts().map((view) => ({
			view,
			active: !!activeId && (view.aliases ?? [view]).some((alias) => keyId(alias.key) === activeId),
			accountNumber: view.account_number ?? undefined,
		}));
		const rank = new Map(rows.map((row) => [row, tightest(row.view, now)]));
		return rows.sort((a, b) => {
			if (a.active !== b.active) return a.active ? -1 : 1;
			if (!a.view.snapshot !== !b.view.snapshot) return a.view.snapshot ? -1 : 1;
			const [leftA, resetA] = rank.get(a) ?? [0, 0];
			const [leftB, resetB] = rank.get(b) ?? [0, 0];
			if (leftA !== leftB) return leftA < leftB ? -1 : 1;
			if (resetA !== resetB) return resetA < resetB ? -1 : 1;
			return 0;
		});
	},
	binding(sessionId: string): SubscriptionKey | null {
		return bindings()[sessionId] ?? null;
	},
	view(sessionId: string): QuotaView | null {
		const key = bindings()[sessionId];
		return key ? (views()[keyId(key)] ?? null) : null;
	},
	/** A PTY can change agents before the registry's next reconciliation pass. */
	viewForAgent(sessionId: string, agent: string): QuotaView | null {
		const view = this.view(sessionId);
		if (!view) return null;
		const { owner, provider } = view.key;
		const matches =
			agent === "ego"
				? owner === "ego"
				: agent === "claude"
					? owner === "claude-code" && provider === "anthropic"
					: agent === "codex"
						? owner === "codex-cli" && provider === "openai-codex"
						: agent === "grok"
							? owner === "grok-cli" && provider === "xai"
							: false;
		return matches ? view : null;
	},
	forOwner(owner: string): QuotaView | null {
		const keys = new Map(
			Object.values(bindings())
				.filter((key): key is SubscriptionKey => key?.owner === owner)
				.map((key) => [keyId(key), key]),
		);
		if (keys.size !== 1) return null;
		const key = keys.values().next().value;
		return key ? (views()[keyId(key)] ?? null) : null;
	},
	async refresh(sessionId: string): Promise<void> {
		const key = this.binding(sessionId);
		if (key) await this.refreshKey(key);
	},
	async refreshKey(key: SubscriptionKey): Promise<QuotaView> {
		const current = epoch;
		const view = await invoke<QuotaView>("refresh_provider_quota", { key });
		if (keyId(view.key) !== keyId(key)) throw new Error("Quota refresh returned another account");
		const version = inventoryVersion;
		const inventory = await invoke<QuotaView[]>("get_provider_quotas");
		if (epoch === current && version === inventoryVersion) replaceInventory(inventory);
		return view;
	},
	start(): Promise<void> {
		if (starting) return starting;
		const current = ++epoch;
		inventoryVersion = 0;
		bindingVersions = new Map();
		starting = (async () => {
			const listeners = await Promise.all([
				listen<QuotaView[]>("provider-quota-changed", ({ payload }) => {
					++inventoryVersion;
					replaceInventory(payload);
				}),
				listen<BindingChange>("provider-quota-binding-changed", ({ payload }) => {
					bindingVersions.set(payload.session_id, (bindingVersions.get(payload.session_id) ?? 0) + 1);
					setBindings((previous) => ({ ...previous, [payload.session_id]: payload.key }));
				}),
			]);
			if (epoch !== current) {
				listeners.forEach((fn) => fn());
				return;
			}
			unlisten = listeners;
			const version = inventoryVersion;
			const initial = await invoke<QuotaView[]>("get_provider_quotas");
			if (epoch !== current) return;
			setBindings((previous) => {
				const next = { ...previous };
				for (const account of initial)
					for (const view of account.aliases ?? [account])
						for (const id of view.session_ids ?? []) {
							if (!bindingVersions.has(id)) next[id] = view.key;
						}
				return next;
			});
			if (version === inventoryVersion) replaceInventory(initial);
		})();
		return starting;
	},
	stop(): void {
		++epoch;
		unlisten.forEach((fn) => fn());
		unlisten = [];
		starting = null;
		setViews({});
		setAccounts([]);
		setBindings({});
	},
};
