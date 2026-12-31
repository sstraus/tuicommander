import { createStore } from "solid-js/store";
import { t } from "../i18n";
import { invoke } from "../invoke";
import { subscribeEvents } from "../transport";
import { appLogger } from "./appLogger";
import { mdTabsStore } from "./mdTabs";
import { toastsStore } from "./toasts";

export interface HandContext {
	path: string;
	branch?: string;
	engagement_note?: string;
	work_item?: { source: "story" | "plan" | "issue" | "pr" | "request"; id: string };
}
export interface HandTarget {
	id: string;
	label: string;
	kind: "bot" | "agent";
	disabled: boolean;
	/** The prerequisite a disabled target is missing; proposed backend field. */
	disabledReason?: string | null;
}
export interface HandReceipt {
	reference: { source: "request"; id: string };
	botId: string;
	text: string;
	state: string;
	sourceObject: { branch?: string; target: string; error?: string; attempt?: HandAttempt };
}
export interface HandAttempt {
	id: string;
	workerSession: string;
	questions: {
		id: string;
		asker: string;
		text: string;
		askedMs: number;
		sourceRef: string;
		answer: { answerer: string; text: string; answeredMs: number; routedToUser: boolean } | null;
	}[];
}
export interface HandTrail {
	receipts: HandReceipt[];
	pendingQuestions: number;
	firstPendingQuestion: string | null;
}
const [state, setState] = createStore<{
	targets: Record<string, HandTarget[]>;
	receipts: Record<string, Record<string, HandReceipt>>;
	focused: HandReceipt | null;
	menu: { context: HandContext; x: number; y: number } | null;
}>({ targets: {}, receipts: {}, focused: null, menu: null });
const pending = new Map<string, Promise<void>>();
function open(receipt: HandReceipt) {
	setState("focused", receipt);
	void invoke<{ name: string }>("get_bot", { id: receipt.botId })
		.then((bot) => mdTabsStore.addBot(receipt.botId, bot.name))
		.catch((error) => appLogger.warn("store", "Cannot open hand receipt bot", error));
}
const refreshing = new Map<string, Promise<void>>();
function refresh(path: string): Promise<void> {
	const existing = refreshing.get(path);
	if (existing) return existing;
	const loading = refreshOnce(path).finally(() => refreshing.delete(path));
	refreshing.set(path, loading);
	return loading;
}
async function refreshOnce(path: string) {
	try {
		setState(
			"receipts",
			path,
			await invoke<Record<string, HandReceipt>>("bot_hand", { input: { action: "receipts", path } }),
		);
	} catch (error) {
		appLogger.warn("store", "Cannot refresh hand receipts", error);
	}
}
let listening = false;
export const handTo = {
	state,
	open,
	refresh,
	closeReceipt() {
		setState("focused", null);
	},
	closeMenu() {
		setState("menu", null);
	},
	showMenu(context: HandContext, event: MouseEvent) {
		event.preventDefault();
		event.stopPropagation();
		void handTo.load(context.path);
		setState("menu", { context, x: event.clientX, y: event.clientY });
	},
	load(path: string) {
		if (!listening) {
			listening = true;
			const changed = () => {
				for (const path of Object.keys(state.receipts)) void refresh(path);
			};
			void subscribeEvents(
				{
					"boss-attention-changed": changed,
					"session-state-changed": changed,
					"session-closed": changed,
					"acp-notice": changed,
				},
				{ onResync: changed },
			);
		}
		const existing = pending.get(path);
		if (existing) return existing;
		const loading = invoke<HandTarget[]>("bot_hand", { input: { action: "targets", path } })
			.then((targets) => {
				setState("targets", path, targets);
			})
			.catch((error) => {
				appLogger.warn("store", "Cannot load hand targets", error);
			})
			.finally(() => pending.delete(path));
		pending.set(path, loading);
		return loading;
	},
	async hand(context: HandContext, target: string) {
		try {
			const receipt = await invoke<HandReceipt>("bot_hand", { input: { action: "hand", ...context, target } });
			await refresh(context.path);
			toastsStore.add(
				`${receipt.reference.id} · ${receipt.state}`,
				receipt.sourceObject.error ?? t("bots.handSuccess", "Work handed by reference"),
				receipt.sourceObject.error ? "warn" : "info",
				false,
				{ label: t("common.open", "Open"), onClick: () => open(receipt) },
				undefined,
				context.path,
			);
		} catch (error) {
			toastsStore.add(t("bots.handFailure", "Cannot hand work"), String(error), "error");
		}
	},
};
