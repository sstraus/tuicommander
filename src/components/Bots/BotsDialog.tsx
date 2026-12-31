import {
	type Component,
	createEffect,
	createMemo,
	createResource,
	createSignal,
	For,
	type JSX,
	on,
	onCleanup,
	Show,
	Suspense,
	untrack,
} from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { createVisibilityInterval } from "../../mobile/utils/visibilityInterval";
import { acpClient } from "../../services/acpClient";
import { createAcpTranscript } from "../../stores/acpTranscript";
import { appLogger } from "../../stores/appLogger";
import { automationsUi } from "../../stores/automations";
import { botsUi } from "../../stores/botsUi";
import { mdTabsStore } from "../../stores/mdTabs";
import { registerModal } from "../../stores/modalStack";
import { needsYouPanel } from "../../stores/needsYouPanel";
import { type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { HttpRpcError } from "../../transport/http";
import type { AcpAnswerSource, AcpAvailableCommand, AcpStreamFrame } from "../../types/acp";
import { cx } from "../../utils";
import { isPerfDebug } from "../../utils/perfDebug";
import { reconcileById } from "../../utils/reconcileById";
import chatStyles from "../AIChatPanel/AIChatPanel.module.css";
import { ChatTabStrip } from "../AIChatPanel/ChatTabStrip";
import { providerOfModel } from "../AIChatPanel/EgoRenewOffer";
import { SessionSettingsDialog } from "../AIChatPanel/SessionControls";
import { Transcript } from "../AIChatPanel/Transcript";
import s from "../StoriesDialog/StoriesDialog.module.css";
import { ComposeControl } from "../shared/ComposeControl";
import { ComposeInformation } from "../shared/ComposeInformation";
import { type ChatPromptReceipt, createChatReceiptProjection } from "../shared/chatReceipts";
import { compactCommand } from "../shared/compactCommand";
import type { ComposePort } from "../shared/composeControlLogic";
import d from "../shared/dialog.module.css";
import { NativeAttentionActions } from "../shared/NativeAttentionActions";
import { Button } from "../ui/Button";
import { Dropdown, type DropdownItem } from "../ui/Dropdown";
import { IconDetach } from "../ui/PanelWindowControls";
import { Select } from "../ui/Select";
import { BotProblemCard } from "./BotProblemCard";
import c from "./BotsDialog.module.css";
import { createBotChat } from "./botChat";
import { createBotSessionSettings } from "./botSessionSettings";
import type { BotProblem } from "./types";

function failureText(failure: unknown): string {
	if (failure instanceof HttpRpcError) return failure.detail;
	if (failure instanceof Error) return failure.message;
	if (failure && typeof failure === "object" && "error" in failure) return String(failure.error);
	return String(failure);
}

interface Bot {
	id: string;
	name: string;
	triggersPaused: boolean;
	/** `model` is the ego `provider/name` the bot runs with. */
	runConfig: { model?: string };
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
	/** First sequence of the page; sent back while polling so the page only grows by appends. */
	from: number;
	/** The `from` that adds the previous page; null at the oldest entry. */
	earlier: number | null;
	/** What stops the bot now; the sections do not repeat it. */
	problem?: BotProblem | null;
}
/** The new events of the open fork of a bot's conversation. */
interface ForkPage {
	connectionId: string;
	sessionId: string;
	createdMs: number;
	frames: AcpStreamFrame[];
	next: number;
}
interface Fork {
	botId: string;
	connectionId: string;
	next: number;
	section: HistorySection;
}
const Section: Component<{
	section: HistorySection;
	egoProvider: () => string | undefined;
	commands: () => AcpAvailableCommand[] | undefined;
	/** Whether a section with this anchor is in the loaded page. */
	loaded: (anchor: string) => boolean;
	receipts: () => ChatPromptReceipt[];
	busy: () => boolean;
	retry: (id: number) => void;
	dismiss: (id: number) => void;
	/** Permissions and questions the bot is blocked on. */
	requests: () => WaitingItem[];
	source?: AcpAnswerSource;
	onRequestShown: () => void;
}> = (props) => {
	const acpTranscript = createAcpTranscript();
	const receiptEntries = createChatReceiptProjection();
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
	return (
		<section id={props.section.anchor ?? undefined}>
			<div class={chatStyles.historyBoundary} title={props.section.sessionId}>
				<time>{new Date(props.section.createdMs).toLocaleString()}</time>
			</div>
			<Show when={props.section.divider?.kind === "rotation" ? props.section.divider : undefined}>
				{(divider) => (
					<aside>
						<h4>{t("bots.rotation", "New session · memory carried")}</h4>
						{/* The previous session may lie before the loaded page; a link to it would do nothing. */}
						<Show when={props.loaded(`bot-session-${divider().previousSession}`)}>
							<a href={`#bot-session-${divider().previousSession}`}>
								{t("bots.previousSession", "Previous session")} · {divider().previousSession}
							</a>
						</Show>
						<pre class={c.carried}>{divider().carried}</pre>
					</aside>
				)}
			</Show>

			<Show
				when={
					props.section.items.length > 0 || props.receipts().length > 0 || props.busy() || props.requests().length > 0
				}
			>
				<Transcript
					entries={() =>
						receiptEntries(acpTranscript.entries(props.section.key), props.receipts(), props.retry, props.dismiss)
					}
					egoProvider={props.egoProvider}
					commands={props.commands}
					busy={props.busy}
					emptyMessage=""
					observeToolDuration={false}
				>
					<For each={props.requests()}>
						{(item) => (
							// One boundary per card: reading a request must not redraw the conversation, the message box or
							// another card, where the user may be typing.
							<Suspense>
								<NativeAttentionActions item={item} source={props.source} onShown={props.onRequestShown} />
							</Suspense>
						)}
					</For>
				</Transcript>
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
	header?: (menu: JSX.Element) => JSX.Element;
	compactMenu?: { items: DropdownItem[]; onSelect: (id: string) => void };
	gates?: JSX.Element;
	onSettings?: () => void;
}> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	if (!props.botId) registerModal(props.onClose, () => modalRoot);
	const [botList, setBotList] = createStore<Bot[]>([]);
	const [bots, { refetch: reloadBots }] = createResource(async () => {
		const result = await invoke<Bot[]>("list_bots");
		// Unchanged rows keep their identity, so a poll does not rebuild the bot selector.
		setBotList(reconcile(result, { key: "id" }));
		return result;
	});
	const [snapshot, setSnapshot] = createStore<History>({ sections: [], nextSeq: 1, from: 1, earlier: null });
	const selected = () => props.botId ?? botsUi.selectedId();
	const setSelected = botsUi.select;
	const [menu, setMenu] = createSignal(false);
	const [confirmDelete, setConfirmDelete] = createSignal(false);
	const [error, setError] = createSignal("");
	const [pending, setPending] = createSignal(false);
	// A rotation can wait for an answer of the user, who can still pause or delete the bot.
	const [rotating, setRotating] = createSignal<readonly string[]>([]);
	let body: HTMLDivElement | undefined;
	let menuButton: HTMLButtonElement | undefined;
	let shownThrough = 0;
	let shownBot = "";
	let shownFrom: number | undefined;
	const acknowledge = () => {
		if (shownBot && shownThrough)
			void invoke("bot_mark_read", { id: shownBot, through: shownThrough })
				.then(() => waitingItemsStore.refresh())
				.catch((failure) => appLogger.error("app", "Cannot acknowledge bot history", failure));
	};
	createEffect(() => {
		if (!bots.error && !selected() && botList.length) setSelected(botList[0].id);
	});
	const chat = createBotChat({
		selected,
		sections: () => snapshot.sections,
		blocked: (id) =>
			!id ||
			!!botList.find((bot) => bot.id === id)?.triggersPaused ||
			(id === selected() && (pending() || !!snapshot.problem?.missing)) ||
			rotating().includes(id),
		reload: async () => {
			await reloadBots();
			await reloadHistory();
		},
		failureText,
		setError,
	});
	const [fork, setFork] = createSignal<Fork>();
	const [forkShown, setForkShown] = createSignal(false);
	const openFork = () => (fork()?.botId === selected() ? fork() : undefined);
	const onFork = () => forkShown() && !!openFork();
	const forkId = () => openFork()?.section.sessionId ?? "";
	const forkChat = createBotChat({
		selected: forkId,
		sections: () => {
			const open = openFork();
			return open ? [open.section] : [];
		},
		blocked: () => !openFork() || !!bot()?.triggersPaused || pending(),
		reload: async () => reloadFork(selected()),
		submit: async ({ botId: sessionId, text, idempotencyKey, steerTurnId }) => {
			const open = fork();
			if (open?.section.sessionId !== sessionId) throw new Error(t("bots.forkEnded", "The fork has ended."));
			await acpClient.prompt(open.connectionId, sessionId, text, [], null, [], idempotencyKey, undefined, steerTurnId);
		},
		failureText,
		setError,
	});
	const endFork = (ended: Fork) => {
		setFork(undefined);
		forkChat.dropQueue(ended.section.sessionId);
	};
	const applyFork = async (botId: string, page: ForkPage | null) => {
		if (selected() !== botId) return;
		const known = openFork();
		if (!page) {
			if (known) {
				endFork(known);
				setError(t("bots.forkLost", "The fork ended because the program of the bot stopped or started again."));
			}
			return;
		}
		if (known && known.section.sessionId !== page.sessionId) {
			// Another view opened a new fork. This page starts in the middle of it: read it from the start.
			endFork(known);
			return;
		}
		const items = page.frames.map((frame) => ({ kind: "event" as const, frame }));
		const next: Fork = {
			botId,
			connectionId: page.connectionId,
			next: page.next,
			section: {
				key: page.sessionId,
				anchor: null,
				sessionId: page.sessionId,
				createdMs: page.createdMs,
				divider: null,
				items: known ? [...known.section.items, ...items] : items,
			},
		};
		if (!known || items.length) setFork(next);
		await forkChat.observe(page.sessionId, [next.section]);
	};
	let forkPoll: Promise<unknown> = Promise.resolve();
	/** One read at a time: two reads from the same position would show its events twice. */
	const queueFork = (work: () => Promise<void>) => {
		const run = forkPoll.then(work);
		forkPoll = run.catch(() => {});
		return run;
	};
	const reloadFork = (botId: string) =>
		queueFork(async () => {
			if (!botId || selected() !== botId) return;
			const from = openFork()?.next ?? 0;
			await applyFork(botId, await invoke<ForkPage | null>("bot_fork_history", { id: botId, from }));
		});
	const startFork = async () => {
		const botId = selected();
		setPending(true);
		setError("");
		try {
			if (!openFork()) await queueFork(async () => applyFork(botId, await invoke<ForkPage>("bot_fork", { id: botId })));
			if (selected() === botId) showFork(true);
		} catch (failure) {
			if (selected() === botId) setError(failureText(failure));
		} finally {
			setPending(false);
		}
	};
	const closeFork = async () => {
		const botId = selected();
		setError("");
		try {
			await queueFork(async () => {
				await invoke("bot_fork_close", { id: botId });
				const ended = fork();
				if (ended?.botId === botId) endFork(ended);
			});
			showFork(false);
		} catch (failure) {
			setError(failureText(failure));
		}
	};
	const showFork = (shown: boolean) => {
		setForkShown(shown);
		atEnd = true;
		requestAnimationFrame(() => {
			if (body) body.scrollTop = body.scrollHeight;
		});
	};
	createEffect(on(selected, () => setForkShown(false), { defer: true }));
	onCleanup(waitingItemsStore.retain());
	const requests = createMemo<WaitingItem[]>((shown) => {
		// A failed read empties the store. Keep the cards until the next read, with the text typed in them.
		const items = waitingItemsStore.snapshot()?.items ?? shown;
		return reconcileById(
			items.filter(
				(item) =>
					item.target?.type === "acp" &&
					item.bot?.id === selected() &&
					(item.target.sessionId === forkId()) === onFork(),
			),
			shown,
			(item) => item.id,
		);
	}, []);
	const visible = () => props.visible?.() ?? true;
	const isAtEnd = () => !!body && body.scrollTop + body.clientHeight >= body.scrollHeight - 1;
	/** Where the user left the page. New content below does not change it; opening a conversation starts at the end. */
	let atEnd = true;
	const typing = () => {
		const field = document.activeElement;
		if (!field || !modalRoot?.contains(field)) return false;
		if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) return !!field.value;
		return field.matches(".cm-content") && !field.querySelector(".cm-placeholder");
	};
	const showRequest = () => {
		if (body && visible() && atEnd && !typing()) body.scrollTop = body.scrollHeight;
	};
	createEffect(() => {
		if (visible() && untrack(requests).length) queueMicrotask(showRequest);
	});
	const [loadedBot, setLoadedBot] = createSignal("");
	let openedBot = "";
	// The page opens at its top. Without a request to show, a user who reads there is not at the end.
	createEffect(() => {
		if (!loadedBot() || openedBot === loadedBot() || !waitingItemsStore.snapshot()) return;
		openedBot = loadedBot();
		// After the scroll event of the page that the previous bot left.
		requestAnimationFrame(() => {
			atEnd = requests().length > 0 || isAtEnd();
			showRequest();
		});
	});
	const orphanEntries = createChatReceiptProjection();
	let historyPoll: Promise<unknown> = Promise.resolve();
	const pollHistory = (id: string, from?: number) => {
		const poll = historyPoll.then(async () => {
			const result = await invoke<History>("bot_history", { id, from });
			await chat.observe(id, result.sections);
			return result;
		});
		historyPoll = poll.catch(() => {});
		return poll;
	};
	const [history, { refetch: reloadHistory }] = createResource(
		() => selected() || false,
		async (id) => {
			if (shownBot !== id) {
				acknowledge();
				shownBot = id;
				shownThrough = 0;
				shownFrom = undefined;
				atEnd = true;
				setSnapshot({ sections: [], nextSeq: 1, from: 1, earlier: null, problem: null });
			}
			const start = isPerfDebug() ? performance.now() : null;
			const result = await pollHistory(id, shownFrom);
			if (shownBot === id) {
				shownFrom = result.from;
				setSnapshot(reconcile(result, { key: "key" }));
				setLoadedBot(id);
				await reloadFork(id).catch((failure) => appLogger.warn("app", "Cannot refresh the fork of a bot", failure));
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
		// A hidden view still refreshes while it holds queued input; nobody has read that page.
		if (!visible() || onFork()) return;
		if (!history.loading && isAtEnd()) shownThrough = snapshot.nextSeq - 1;
	};
	createEffect(() => {
		if (!history.loading && !history.error) queueMicrotask(observeRead);
	});
	onCleanup(acknowledge);
	let polling = false;
	createVisibilityInterval(() => {
		if (polling || history.loading) return;
		polling = true;
		void (async () => {
			try {
				const queued = chat.queuedBotIds();
				const selectedBot = selected();
				if (
					((props.visible?.() ?? true) || queued.includes(selectedBot) || forkChat.queuedBotIds().length) &&
					selectedBot
				) {
					// Another client can pause or resume the bot.
					await reloadBots();
					await reloadHistory();
				}
				for (const id of queued) {
					if (id === selectedBot) continue;
					try {
						await pollHistory(id);
					} catch (failure) {
						appLogger.warn("app", "Cannot refresh queued bot conversation", failure);
					}
				}
			} finally {
				polling = false;
			}
		})();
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
			setError(failureText(failure));
			return false;
		} finally {
			setPending(false);
		}
	};
	const rotate = async () => {
		const id = selected();
		setRotating((ids) => [...ids, id]);
		setError("");
		try {
			await invoke("bot_rotate", { id });
			await reloadBots();
			await reloadHistory();
		} catch (failure) {
			if (selected() === id) setError(failureText(failure));
		} finally {
			setRotating((ids) => ids.filter((other) => other !== id));
		}
	};
	const forkActivity = (id: string, busy: boolean) =>
		(waitingItemsStore.snapshot()?.items ?? []).some(
			(item) =>
				item.target?.type === "acp" &&
				item.bot?.id === selected() &&
				(id ? item.target.sessionId === id : item.target.sessionId !== forkId()),
		)
			? "awaiting"
			: busy
				? "busy"
				: "idle";
	const sessionSettings = createBotSessionSettings({
		selected,
		session: chat.session,
		busy: chat.busy,
		reload: async () => {
			await reloadHistory();
		},
		failureText,
	});
	const [settingsOpen, setSettingsOpen] = createSignal(false);
	// The settings window is for the main conversation; a fork takes its model and effort from it.
	const [contextOpen, setContextOpen] = createSignal(false);
	const composePort: ComposePort = {
		...chat.port,
		identity: selected,
		context: {
			available: () => !!chat.session(),
			usage: () => chat.session()?.attachment.usage?.context ?? null,
			open: contextOpen,
			setOpen: setContextOpen,
			// A bot starts a fresh session from its own menu.
			reset: () => undefined,
			// A paused bot starts no turn, and a compaction can be one.
			compact: () =>
				chat.port.blocked?.()
					? undefined
					: compactCommand({
							capabilities: () => chat.session()?.capabilities,
							availableCommands: () => chat.session()?.attachment.availableCommands,
							busy: chat.busy,
							compact: chat.compact,
						}),
		},
		settings: {
			...sessionSettings.port,
			open: () => {
				sessionSettings.refresh();
				setSettingsOpen(true);
			},
		},
	};
	const bot = () => (bots.error ? undefined : botList.find((item) => item.id === selected()));
	const botMenu = (
		<>
			<Button
				ref={menuButton}
				variant="ghost"
				shape="icon"
				aria-label={t("bots.menu", "Bot menu")}
				title={t("bots.menu", "Bot menu")}
				aria-expanded={menu()}
				disabled={!selected() || pending()}
				onClick={() => setMenu(!menu())}
			>
				<svg
					width={props.compactMenu ? "20" : "14"}
					height={props.compactMenu ? "20" : "14"}
					viewBox="0 0 24 24"
					fill="currentColor"
					aria-hidden="true"
				>
					<circle cx="12" cy="5" r="2" />
					<circle cx="12" cy="12" r="2" />
					<circle cx="12" cy="19" r="2" />
				</svg>
			</Button>
			<Dropdown
				anchor={() => menuButton?.getBoundingClientRect()}
				visible={menu()}
				onClose={() => setMenu(false)}
				items={[
					...(props.compactMenu?.items ?? []),
					{
						id: "pause",
						label: bot()?.triggersPaused ? t("bots.resume", "Resume triggers") : t("bots.pause", "Pause triggers"),
					},
					{ id: "stop", label: t("bots.stopChildren", "Stop all child sessions") },
					{ id: "automations", label: t("bots.automations", "Automations") },
					{
						id: "rotate",
						label: t("bots.rotate", "Rotate session"),
						disabled: rotating().includes(selected()),
					},
					// Unknown until the program of the bot has answered once.
					...(chat.session()?.capabilities?.fork ? [{ id: "fork", label: t("bots.fork", "Fork conversation") }] : []),
					{ id: "delete", label: t("bots.delete", "Delete bot") },
				]}
				onSelect={(id) => {
					setMenu(false);
					if (props.compactMenu?.items.some((item) => item.id === id)) {
						props.compactMenu.onSelect(id);
					} else if (id === "automations") {
						const id = selected();
						props.onClose();
						automationsUi.openBot(id);
					} else if (id === "delete") setConfirmDelete(true);
					else if (id === "rotate") void rotate();
					else if (id === "fork") void startFork();
					else
						void action(
							id === "pause" ? "bot_pause" : "bot_stop_children",
							id === "pause" ? { paused: !bot()?.triggersPaused } : {},
						);
				}}
			/>
		</>
	);
	return (
		<>
			<div class={props.botId ? c.embedded : d.overlay} onClick={props.botId ? undefined : props.onClose}>
				<div
					ref={modalRoot}
					class={props.botId ? c.embedded : s.dialog}
					role={props.botId ? "region" : "dialog"}
					aria-modal={props.botId ? undefined : "true"}
					aria-label={t("bots.title", "Bots")}
					onClick={(event) => event.stopPropagation()}
				>
					{props.header?.(botMenu)}
					<Show when={!props.botId}>
						<header class={`${s.header} ${c.header}`}>
							<div class={s.headerTitle}>
								<h2>{t("bots.title", "Bots")}</h2>
								<Select
									aria-label={t("bots.select", "Select bot")}
									value={selected()}
									onChange={(event) => {
										setConfirmDelete(false);
										setSelected(event.currentTarget.value);
									}}
								>
									<For each={botList}>{(item) => <option value={item.id}>{item.name}</option>}</For>
								</Select>
							</div>
							<div class={`${s.headerTools} ${c.tools}`}>
								<Button
									shape="icon"
									variant="ghost"
									aria-label={t("bots.new", "New bot")}
									title={t("bots.new", "New bot")}
									onClick={() => {
										props.onClose();
										botsUi.create();
									}}
								>
									+
								</Button>
								<Button
									shape="icon"
									variant="ghost"
									aria-label={t("bots.openConversation", "Open conversation")}
									title={t("bots.openConversation", "Open conversation")}
									disabled={!bot()}
									onClick={() => {
										const selectedBot = bot();
										if (selectedBot) {
											props.onClose();
											mdTabsStore.addBot(selectedBot.id, selectedBot.name);
										}
									}}
								>
									<IconDetach />
								</Button>
								{botMenu}
								<Button
									shape="icon"
									variant="ghost"
									aria-label={t("common.close", "Close")}
									title={t("common.close", "Close")}
									onClick={props.onClose}
								>
									<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
										<path d="M4.1 3L8 6.9 11.9 3l1.1 1.1L9.1 8l3.9 3.9-1.1 1.1L8 9.1 4.1 13 3 11.9 6.9 8 3 4.1z" />
									</svg>
								</Button>
							</div>
						</header>
					</Show>
					<Show when={openFork()}>
						<ChatTabStrip active={onFork() ? "fork" : "main"} label={t("bots.conversations", "Bot conversations")}>
							<For each={[false, true]}>
								{(forked) => (
									<div class={cx(chatStyles.chatTab, onFork() === forked && chatStyles.chatTabActive)}>
										<Button
											class={chatStyles.chatTabButton}
											variant="ghost"
											role="tab"
											aria-selected={onFork() === forked}
											onClick={() => showFork(forked)}
										>
											<span
												class={chatStyles.chatTabIndicator}
												data-activity={forked ? forkActivity(forkId(), forkChat.busy()) : forkActivity("", chat.busy())}
												aria-hidden="true"
											/>
											<span class={chatStyles.chatTabTitle}>
												{forked ? t("bots.forkTab", "Fork") : t("bots.mainTab", "Main conversation")}
											</span>
										</Button>
										<Show when={forked}>
											<Button
												variant="ghost"
												shape="icon"
												aria-label={t("bots.closeFork", "Close fork")}
												title={t("bots.closeFork", "Close fork")}
												onClick={() => void closeFork()}
											>
												<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
													<path d="M2.8 2l3.2 3.2L9.2 2l.8.8L6.8 6l3.2 3.2-.8.8L6 6.8 2.8 10l-.8-.8L5.2 6 2 2.8z" />
												</svg>
											</Button>
										</Show>
									</div>
								)}
							</For>
						</ChatTabStrip>
					</Show>
					<Show when={!onFork() && snapshot.problem}>
						{(problem) => (
							<BotProblemCard
								problem={problem()}
								disabled={pending()}
								onCheck={() => action("bot_check_setup")}
								onSettings={props.onSettings}
							/>
						)}
					</Show>
					<div
						class={`${c.history} ${chatStyles.embeddedConversation}`}
						ref={body}
						onScroll={() => {
							if (visible()) atEnd = isAtEnd();
							observeRead();
						}}
					>
						<Show when={bots.error || history.error || error()}>
							<p role="alert">{error() || failureText(bots.error || history.error)}</p>
						</Show>
						<Show when={bots.state !== "pending" && !bots.error && !botList.length}>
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
						<Show when={!onFork()}>{props.gates}</Show>
						<Show when={!onFork() && snapshot.earlier}>
							{(earlier) => (
								<Button
									disabled={history.loading}
									onClick={() => {
										shownFrom = earlier();
										void reloadHistory();
									}}
								>
									{t("bots.showEarlier", "Show earlier history")}
								</Button>
							)}
						</Show>
						<Show when={onFork() && fork()?.section}>
							{(section) => (
								<Section
									section={section()}
									egoProvider={() => providerOfModel(sessionSettings.model() ?? bot()?.runConfig.model)}
									commands={() => forkChat.session()?.attachment.availableCommands}
									loaded={() => false}
									receipts={forkChat.local}
									busy={forkChat.busy}
									retry={forkChat.retry}
									dismiss={forkChat.dismiss}
									requests={() => (needsYouPanel.listOpen() ? [] : requests())}
									source={props.compactMenu ? "phone" : undefined}
									onRequestShown={showRequest}
								/>
							)}
						</Show>
						<For each={onFork() ? [] : snapshot.sections}>
							{(section) => (
								<Section
									section={section}
									egoProvider={() => providerOfModel(sessionSettings.model() ?? bot()?.runConfig.model)}
									commands={() => chat.session()?.attachment.availableCommands}
									loaded={(anchor) => snapshot.sections.some((loaded) => loaded.anchor === anchor)}
									receipts={() => (section === snapshot.sections.at(-1) ? chat.local() : [])}
									busy={() => section === snapshot.sections.at(-1) && chat.busy()}
									retry={chat.retry}
									dismiss={chat.dismiss}
									requests={() => (section === snapshot.sections.at(-1) && !needsYouPanel.listOpen() ? requests() : [])}
									source={props.compactMenu ? "phone" : undefined}
									onRequestShown={showRequest}
								/>
							)}
						</For>
						<Show when={!onFork() && !snapshot.sections.length && chat.local().length}>
							<Transcript
								entries={() => orphanEntries([], chat.local(), chat.retry, chat.dismiss)}
								commands={() => chat.session()?.attachment.availableCommands}
								busy={chat.busy}
								emptyMessage=""
								observeToolDuration={false}
							/>
						</Show>
					</div>
					<Show when={bot()?.triggersPaused}>
						<div class={c.resume} role="status">
							<p>
								{t(
									"bots.pausedComposer",
									"This bot is paused and refuses messages. Resuming also lets its enabled triggers start work.",
								)}
							</p>
							<Button
								variant="primary"
								disabled={pending()}
								onClick={() => void action("bot_pause", { paused: false })}
							>
								{t("bots.resumeBot", "Resume bot")}
							</Button>
						</div>
					</Show>
					<div class={c.composer}>
						<Show
							when={onFork() || !snapshot.problem?.missing}
							fallback={
								<p class={c.notInstalled}>
									{t("bots.cannotMessage", "You can write to this bot when {executable} is installed.", {
										executable: snapshot.problem?.missing?.executable ?? "",
									})}
								</p>
							}
						>
							<ComposeControl
								label={t("bots.message", "Message to bot")}
								placeholder={t("aiChat.messagePlaceholder", "Write a message…")}
								layout="row"
								port={onFork() ? { ...forkChat.port, identity: forkId } : composePort}
								mobileInformation={
									props.compactMenu && !onFork() ? () => <ComposeInformation port={composePort} embedded /> : undefined
								}
							/>
						</Show>
					</div>
				</div>
			</div>
			<Show when={settingsOpen()}>
				<SessionSettingsDialog chat={sessionSettings.chat} onClose={() => setSettingsOpen(false)} />
			</Show>
		</>
	);
};
