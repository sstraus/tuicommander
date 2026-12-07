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
let changedViews = new Set<string>();
let bindingVersions = new Map<string, number>();

export const providerQuotaStore = {
	overview(sessionId?: string, agent?: string): { view: QuotaView; active: boolean }[] {
		const active = sessionId && agent ? this.viewForAgent(sessionId, agent)?.key : null;
		const activeId = active && keyId(active);
		const rows = new Map<string, { view: QuotaView; active: boolean }>();
		for (const view of Object.values(views())) {
			const id = keyId(view.key);
			const codex =
				view.key.provider === "openai-codex" || (view.key.owner === "ego" && view.key.provider === "openai");
			const account = codex && view.snapshot?.account;
			const group = account ? `codex:${account}` : id;
			const previous = rows.get(group);
			const prefer =
				!previous ||
				(view.state === "fresh" && previous.view.state !== "fresh") ||
				((view.state === "fresh") === (previous.view.state === "fresh") &&
					(view.snapshot?.observed_at_ms ?? 0) > (previous.view.snapshot?.observed_at_ms ?? 0));
			rows.set(group, { view: prefer ? view : previous.view, active: id === activeId || previous?.active === true });
		}
		return [...rows.values()];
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
		if (!key) return;
		const current = epoch;
		const id = keyId(key);
		const before = views()[id];
		const view = await invoke<QuotaView>("refresh_provider_quota", { key });
		if (epoch === current && keyId(view.key) === id && views()[id] === before)
			setViews((previous) => ({ ...previous, [id]: view }));
	},
	start(): Promise<void> {
		if (starting) return starting;
		const current = ++epoch;
		changedViews = new Set();
		bindingVersions = new Map();
		starting = (async () => {
			const listeners = await Promise.all([
				listen<QuotaView>("provider-quota-changed", ({ payload }) => {
					changedViews.add(keyId(payload.key));
					setViews((previous) => ({ ...previous, [keyId(payload.key)]: payload }));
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
			const initial = await invoke<QuotaView[]>("get_provider_quotas");
			if (epoch !== current) return;
			setBindings((previous) => {
				const next = { ...previous };
				for (const view of initial)
					for (const id of view.session_ids ?? []) {
						if (!bindingVersions.has(id)) next[id] = view.key;
					}
				return next;
			});
			setViews((previous) => {
				const next = { ...previous };
				for (const view of initial) if (!changedViews.has(keyId(view.key))) next[keyId(view.key)] = view;
				return next;
			});
		})();
		return starting;
	},
	stop(): void {
		++epoch;
		unlisten.forEach((fn) => fn());
		unlisten = [];
		starting = null;
		setViews({});
		setBindings({});
	},
};
