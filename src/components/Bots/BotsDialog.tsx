import {
	type Component,
	createEffect,
	createResource,
	createSignal,
	For,
	type JSX,
	onCleanup,
	Show,
	untrack,
} from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { createVisibilityInterval } from "../../mobile/utils/visibilityInterval";
import { acpTranscript } from "../../stores/acpTranscript";
import { appLogger } from "../../stores/appLogger";
import { automationsUi } from "../../stores/automations";
import { botsUi } from "../../stores/botsUi";
import { mdTabsStore } from "../../stores/mdTabs";
import { registerModal } from "../../stores/modalStack";
import type { AcpStreamFrame } from "../../types/acp";
import { isPerfDebug } from "../../utils/perfDebug";
import { Transcript } from "../AIChatPanel/Transcript";
import s from "../StoriesDialog/StoriesDialog.module.css";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Dropdown } from "../ui/Dropdown";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import c from "./BotsDialog.module.css";

interface Bot {
	id: string;
	name: string;
	triggersPaused: boolean;
}
interface HistorySection {
	key: string;
	anchor: string | null;
	sessionId: string;
	createdMs: number;
	divider: { kind: "rotation"; previousSession: string; carried: string } | { kind: "needsYou"; reason: string } | null;
	items: ({ kind: "event"; frame: AcpStreamFrame } | { kind: "unread" } | { kind: "needsYou"; reason: string })[];
}
interface History {
	sections: HistorySection[];
	nextSeq: number;
}
const Section: Component<{ section: HistorySection }> = (props) => {
	let applied: string[] = [];
	createEffect(() => {
		const items = [...props.section.items];
		const identities = items.map((item) =>
			item.kind === "event" && item.frame.kind === "event"
				? `${item.frame.connectionId}:${item.frame.generation}:${item.frame.sequence}`
				: JSON.stringify(item),
		);
		untrack(() => {
			if (applied.length > identities.length || applied.some((identity, index) => identity !== identities[index])) {
				acpTranscript.clear(props.section.key);
				applied = [];
			}
			for (const item of items.slice(applied.length)) {
				if (item.kind === "event") acpTranscript.applyFrame(item.frame);
				else
					acpTranscript.noteHistory(
						props.section.key,
						item.kind === "unread" ? t("bots.sinceLeft", "Since you left") : item.reason,
					);
			}
			applied = identities;
		});
	});
	onCleanup(() => acpTranscript.clear(props.section.key));
	return (
		<section id={props.section.anchor ?? undefined}>
			<p>
				<time>{new Date(props.section.createdMs).toLocaleString()}</time> · {props.section.sessionId}
			</p>
			<Show when={props.section.divider?.kind === "rotation" ? props.section.divider : undefined}>
				{(divider) => (
					<aside>
						<h4>{t("bots.rotation", "New session · memory carried")}</h4>
						<a href={`#bot-session-${divider().previousSession}`}>
							{t("bots.previousSession", "Previous session")} · {divider().previousSession}
						</a>
						<pre class={c.carried}>{divider().carried}</pre>
					</aside>
				)}
			</Show>

			<Show when={props.section.items.length > 0}>
				<Transcript
					entries={() => acpTranscript.entries(props.section.key)}
					busy={() => false}
					emptyMessage=""
					observeToolDuration={false}
				/>
			</Show>
		</section>
	);
};

/** Lifecycle UI; the bot workspace can host the conversation independently of this menu. */
export const BotsDialog: Component<{
	onClose: () => void;
	botId?: string;
	visible?: () => boolean;
	onDeleted?: () => void;
	header?: JSX.Element;
	gates?: JSX.Element;
}> = (props) => {
	if (!props.botId) registerModal(props.onClose);
	const [botList, setBotList] = createSignal<Bot[]>([]);
	const [bots, { refetch: reloadBots }] = createResource(async () => {
		const result = await invoke<Bot[]>("list_bots");
		setBotList(result);
		return result;
	});
	const [snapshot, setSnapshot] = createStore<History>({ sections: [], nextSeq: 1 });
	const selected = () => props.botId ?? botsUi.selectedId();
	const setSelected = botsUi.select;
	const [menu, setMenu] = createSignal(false);
	const [confirmDelete, setConfirmDelete] = createSignal(false);
	const [text, setText] = createSignal("");
	const [error, setError] = createSignal("");
	const [pending, setPending] = createSignal(false);
	let body: HTMLDivElement | undefined;
	let menuButton: HTMLButtonElement | undefined;
	let shownThrough = 0;
	let shownBot = "";
	const acknowledge = () => {
		if (shownBot && shownThrough)
			void invoke("bot_mark_read", { id: shownBot, through: shownThrough }).catch((failure) =>
				appLogger.error("app", "Cannot acknowledge bot history", failure),
			);
	};
	createEffect(() => {
		if (!bots.error && !selected() && botList().length) setSelected(botList()[0].id);
	});
	const [history, { refetch: reloadHistory }] = createResource(
		() => selected() || false,
		async (id) => {
			if (shownBot !== id) {
				acknowledge();
				shownBot = id;
				shownThrough = 0;
			}
			const start = isPerfDebug() ? performance.now() : null;
			const result = await invoke<History>("bot_history", { id });
			if (shownBot === id) {
				setSnapshot(reconcile(result, { key: "key" }));
				if (start !== null && isPerfDebug()) {
					const refreshMs = performance.now() - start;
					appLogger.debug("app", "Bot history refresh", {
						refreshMs,
						jsonBytes: new Blob([JSON.stringify(result)]).size,
						sections: result.sections.length,
						nextSeq: result.nextSeq,
					});
				}
			}
			return result;
		},
	);
	const observeRead = () => {
		if (body && !history.loading && body.scrollTop + body.clientHeight >= body.scrollHeight - 1)
			shownThrough = snapshot.nextSeq - 1;
	};
	createEffect(() => {
		if (!history.loading && !history.error) queueMicrotask(observeRead);
	});
	onCleanup(acknowledge);
	createVisibilityInterval(() => {
		if ((props.visible?.() ?? true) && selected() && !history.loading) void reloadHistory();
	}, 2000);
	const action = async (command: string, args: Record<string, unknown> = {}) => {
		setPending(true);
		setError("");
		try {
			await invoke(command, { id: selected(), ...args });
			await reloadBots();
			await reloadHistory();
			return true;
		} catch (failure) {
			setError(
				typeof failure === "object" && failure !== null && "error" in failure ? String(failure.error) : String(failure),
			);
			return false;
		} finally {
			setPending(false);
		}
	};
	const bot = () => (bots.error ? undefined : botList().find((item) => item.id === selected()));
	return (
		<div class={props.botId ? c.embedded : d.overlay} onClick={props.botId ? undefined : props.onClose}>
			<div
				class={props.botId ? c.embedded : s.dialog}
				role={props.botId ? "region" : "dialog"}
				aria-modal={props.botId ? undefined : "true"}
				aria-label={t("bots.title", "Bots")}
				onClick={(event) => event.stopPropagation()}
			>
				{props.header}
				<div class={d.header}>
					<Show when={!props.botId}>
						<h4>{t("bots.title", "Bots")}</h4>
						<Button
							onClick={() => {
								botsUi.create();
								props.onClose();
							}}
						>
							{t("bots.new", "New bot")}
						</Button>
					</Show>
					<Show when={!props.botId}>
						<Select
							aria-label={t("bots.select", "Select bot")}
							value={selected()}
							onChange={(event) => {
								setConfirmDelete(false);
								setSelected(event.currentTarget.value);
							}}
						>
							<For each={botList()}>{(item) => <option value={item.id}>{item.name}</option>}</For>
						</Select>
					</Show>
					<Show when={!props.botId}>
						<Button
							disabled={!bot()}
							onClick={() => {
								const selectedBot = bot();
								if (selectedBot) {
									mdTabsStore.addBot(selectedBot.id, selectedBot.name);
									props.onClose();
								}
							}}
						>
							{t("bots.openConversation", "Open conversation")}
						</Button>
					</Show>
					<Button ref={menuButton} disabled={!selected() || pending()} onClick={() => setMenu(!menu())}>
						{t("bots.menu", "Bot menu")}
					</Button>
					<Dropdown
						anchor={() => menuButton?.getBoundingClientRect()}
						visible={menu()}
						onClose={() => setMenu(false)}
						items={[
							{
								id: "pause",
								label: bot()?.triggersPaused ? t("bots.resume", "Resume triggers") : t("bots.pause", "Pause triggers"),
							},
							{ id: "stop", label: t("bots.stopChildren", "Stop all child sessions") },
							{ id: "automations", label: t("bots.automations", "Automations") },
							{ id: "rotate", label: t("bots.rotate", "Rotate session") },
							{ id: "delete", label: t("bots.delete", "Delete bot") },
						]}
						onSelect={(id) => {
							setMenu(false);
							if (id === "automations") {
								automationsUi.openBot(selected());
								props.onClose();
							} else if (id === "delete") setConfirmDelete(true);
							else
								void action(
									id === "pause" ? "bot_pause" : id === "stop" ? "bot_stop_children" : "bot_rotate",
									id === "pause" ? { paused: !bot()?.triggersPaused } : {},
								);
						}}
					/>
					<Show when={!props.botId}>
						<Button onClick={props.onClose}>{t("common.close", "Close")}</Button>
					</Show>
				</div>
				<div class={c.history} ref={body} onScroll={observeRead}>
					<Show when={bots.error || history.error || error()}>
						<p role="alert">{error() || String(bots.error || history.error)}</p>
					</Show>
					<Show when={!bots.loading && !bots.error && !botList().length}>
						<p>{t("bots.empty", "No bots are configured.")}</p>
					</Show>
					<Show when={bot()?.triggersPaused}>
						<p role="status">{t("bots.paused", "Triggers paused. New work will be refused.")}</p>
					</Show>
					<Show when={confirmDelete()}>
						<div role="alertdialog" aria-label={t("bots.delete", "Delete bot")}>
							<p>
								{t(
									"bots.confirmDelete",
									"Delete this bot and stop all its child sessions? History is retained for 30 days.",
								)}
							</p>
							<Button
								disabled={pending()}
								onClick={() =>
									void action("delete_bot", { confirmed: true }).then((ok) => {
										if (ok) {
											setConfirmDelete(false);
											const deletedId = selected();
											setSelected("");
											for (const tabId of mdTabsStore.getIds()) {
												const tab = mdTabsStore.get(tabId);
												if (tab?.type === "bot" && tab.botId === deletedId) mdTabsStore.remove(tabId);
											}
											props.onDeleted?.();
										}
									})
								}
							>
								{t("bots.confirm", "Confirm deletion")}
							</Button>
							<Button onClick={() => setConfirmDelete(false)}>{t("common.cancel", "Cancel")}</Button>
						</div>
					</Show>
					{props.gates}
					<For each={snapshot.sections}>{(section) => <Section section={section} />}</For>
				</div>
				<Show when={bot()?.triggersPaused}>
					<div class={c.resume} role="status">
						<p>
							{t(
								"bots.pausedComposer",
								"This bot is paused and refuses messages. Resuming also lets its enabled triggers start work.",
							)}
						</p>
						<Button variant="primary" disabled={pending()} onClick={() => void action("bot_pause", { paused: false })}>
							{t("bots.resumeBot", "Resume bot")}
						</Button>
					</div>
				</Show>
				<div class={d.actions}>
					<Textarea
						aria-label={t("bots.message", "Message to bot")}
						value={text()}
						onInput={(event) => setText(event.currentTarget.value)}
					/>
					<Button
						disabled={!selected() || pending() || !text().trim() || !!bot()?.triggersPaused}
						onClick={() =>
							void action("bot_submit", { text: text() }).then((ok) => {
								if (ok) setText("");
							})
						}
					>
						{t("bots.send", "Send")}
					</Button>
				</div>
			</div>
		</div>
	);
};
