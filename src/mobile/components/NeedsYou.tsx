import {
	createEffect,
	createMemo,
	createSignal,
	createUniqueId,
	For,
	lazy,
	on,
	onCleanup,
	onMount,
	Show,
	Suspense,
} from "solid-js";
import { inboxStatusLabel } from "../../components/InboxPanel/labels";
import { NativeAttentionActions } from "../../components/shared/NativeAttentionActions";
import { OutsideRequestActions } from "../../components/shared/OutsideRequestActions";
import { QuestionTicketActions } from "../../components/shared/QuestionTicketActions";
import { isDismissible, TriggerAttentionActions } from "../../components/shared/TriggerAttentionActions";
import { Button } from "../../components/ui/Button";
import { CloseIcon } from "../../components/ui/CloseIcon";
import { t } from "../../i18n";
import { inboxStore, waitsForUser } from "../../stores/inbox";
import type { InboxEntry, MobileInboxSource } from "../../stores/inboxTypes";
import { registerModal } from "../../stores/modalStack";
import { needsYouPanel } from "../../stores/needsYouPanel";
import { storiesUi } from "../../stores/storiesUi";
import { waitingItemsStore } from "../../stores/waitingItems";
import styles from "./NeedsYou.module.css";

const StoriesDialog = lazy(() =>
	import("../../components/StoriesDialog/StoriesDialog").then((m) => ({ default: m.StoriesDialog })),
);

const QUESTION_STATUS: ReadonlySet<string> = new Set([
	"progress_question",
	"terminal_question",
	"question_ticket",
	"acp_question",
	"acp_permission",
	"help",
	"approval",
	"outside_request",
]);
/** Failures use the error colour, as in the sidebar. */
const FAILED_STATUS: ReadonlySet<string> = new Set([
	"trigger_error",
	"run_failed",
	"run_timed_out",
	"lost_worker",
	"error",
]);
const isQuestion = (entry: InboxEntry) =>
	entry.section === "answer" && (/workflow:[^:]+:/.test(entry.waiting?.id ?? "") || QUESTION_STATUS.has(entry.status));

function age(sinceMs: number, now: number): string {
	const minutes = Math.max(0, Math.floor((now - sinceMs) / 60_000));
	if (minutes < 60) return `${minutes} min`;
	return minutes < 1440 ? `${Math.floor(minutes / 60)} h` : `${Math.floor(minutes / 1440)} d`;
}

/** The entry in the header: filled while a question waits, an outline for failures and checks. */
export function NeedsYouChip(props: { open: boolean; onOpen: () => void; hideWhenEmpty?: boolean }) {
	const count = () => inboxStore.needsYouCount();
	return (
		<Show when={!props.hideWhenEmpty || count() > 0}>
			<Button
				variant="ghost"
				class={styles.chip}
				aria-haspopup="dialog"
				aria-expanded={props.open}
				onClick={() => props.onOpen()}
			>
				<span
					class={styles.pill}
					data-state={count() === 0 ? "empty" : inboxStore.entries().some(isQuestion) ? "question" : "waiting"}
				>
					{t("agentsSection.needsYou", "Needs you")} <span>{count()}</span>
				</span>
			</Button>
		</Show>
	);
}

/** Keeps the Inbox live for the chip and shows the sheet and the story that an entry opens. */
export function NeedsYou(props: MobileInboxSource & { open: boolean; onClose: () => void }) {
	onMount(() => onCleanup(inboxStore.retain(props)));
	createEffect(() => {
		const listOpen = props.open;
		// A failed read empties the list for a moment. The page below must not take over its requests and lose them again.
		if (waitingItemsStore.snapshot()) needsYouPanel.setListOpen(listOpen);
	});
	onCleanup(() => needsYouPanel.setListOpen(false));
	return (
		<>
			<Show when={props.open}>
				<NeedsYouSheet onClose={props.onClose} onSettings={props.onSettings} />
			</Show>
			<Suspense>
				<Show when={storiesUi.visible() && storiesUi.location()} keyed>
					{(location) => (
						<StoriesDialog
							project={location.project}
							connectionId={location.connectionId}
							onClose={storiesUi.close}
							mobile
						/>
					)}
				</Show>
			</Suspense>
		</>
	);
}

function NeedsYouSheet(props: { onClose: () => void; onSettings?: () => void }) {
	let sheet: HTMLElement | undefined;
	const listId = createUniqueId();
	const [now, setNow] = createSignal(Date.now());
	const [more, setMore] = createSignal<"read" | "activity">();
	onMount(() => {
		const timer = setInterval(() => setNow(Date.now()), 60_000);
		onCleanup(() => clearInterval(timer));
	});
	registerModal(
		() => props.onClose(),
		() => sheet,
	);
	const section = (id: InboxEntry["section"]) => inboxStore.entries().filter((entry) => entry.section === id);
	// Questions first, the oldest on top: an agent waits for each of them. Then failures, then checks.
	// A failed read clears the snapshot: keep the rows, and the text typed in them, until the next good read.
	const toAnswer = createMemo<InboxEntry[]>((previous) => {
		if (!waitingItemsStore.snapshot() && previous.length > 0) return previous;
		const entries = inboxStore.entries().filter(waitsForUser);
		const others = entries.filter((entry) => !isQuestion(entry));
		const failed = (entry: InboxEntry) => FAILED_STATUS.has(entry.status);
		return [
			...entries.filter(isQuestion).reverse(),
			...others.filter(failed),
			...others.filter((entry) => !failed(entry)),
		];
	}, []);
	// The last answer ends the visit; a sheet opened to read results stays.
	createEffect(
		on(
			() => toAnswer().length,
			(count, previous) => {
				if (count === 0 && previous) props.onClose();
			},
		),
	);
	const oldest = () => toAnswer().find(isQuestion);
	const openEntry = (entry: InboxEntry) => {
		// First close: the returned focus must not take it from the opened view.
		props.onClose();
		entry.open(props.onSettings);
	};
	const rows = (entries: () => InboxEntry[]) => {
		const byId = createMemo(() => new Map(entries().map((entry) => [entry.id, entry])));
		return (
			<For each={[...byId().keys()]}>
				{(id) => (
					<Show when={byId().get(id)}>
						{(entry) => <NeedsYouItem entry={entry()} now={now()} onOpen={() => openEntry(entry())} />}
					</Show>
				)}
			</For>
		);
	};
	return (
		<div class={styles.backdrop} onClick={(event) => event.target === event.currentTarget && props.onClose()}>
			<section
				ref={sheet}
				class={styles.sheet}
				role="dialog"
				aria-modal="true"
				aria-label={t("agentsSection.needsYou", "Needs you")}
			>
				<header class={styles.header}>
					<strong>
						{t("agentsSection.needsYou", "Needs you")} ({toAnswer().length})
					</strong>
					<small>
						<Show when={oldest()}>
							{(entry) => (
								<>
									{t("mobile.needsYou.oldest", "oldest question")} {age(entry().timeMs, now())}
								</>
							)}
						</Show>
					</small>
					<Button
						shape="icon"
						variant="ghost"
						aria-label={t("mobile.needsYou.close", "Close Needs you")}
						onClick={() => props.onClose()}
					>
						<CloseIcon size={16} />
					</Button>
				</header>
				<div class={styles.list}>
					<Show when={inboxStore.loading()}>
						<p class={styles.message} role="status">
							{t("inbox.loading", "Loading Inbox…")}
						</p>
					</Show>
					<Show when={inboxStore.failed()}>
						<p class={styles.message} role="status">
							{t("inbox.failed", "Some Inbox items could not be loaded.")}
						</p>
					</Show>
					<Show
						when={
							!inboxStore.loading() && !inboxStore.failed() && !inboxStore.unreadCount() && !inboxStore.needsYouCount()
						}
					>
						<p class={styles.message}>{t("inbox.empty", "Everything is read")}</p>
					</Show>
					{rows(toAnswer)}
					<div class={styles.more}>
						<For
							each={[
								{ id: "read" as const, label: () => t("inbox.toRead", "To read") },
								{ id: "activity" as const, label: () => t("inbox.activity", "Activity") },
							]}
						>
							{(item) => (
								<Show when={section(item.id).length > 0}>
									<Button
										variant="ghost"
										aria-expanded={more() === item.id}
										aria-controls={listId}
										onClick={() => setMore((current) => (current === item.id ? undefined : item.id))}
									>
										{item.label()} ({section(item.id).length})
									</Button>
								</Show>
							)}
						</For>
					</div>
					<div id={listId}>
						<Show when={more()} keyed>
							{(id) => rows(() => section(id))}
						</Show>
					</div>
				</div>
			</section>
		</div>
	);
}

function NeedsYouItem(props: { entry: InboxEntry; now: number; onOpen: () => void }) {
	const entry = () => props.entry;
	const ticket = () => {
		const target = waitsForUser(entry()) ? entry().waiting?.target : undefined;
		return target?.type === "question" ? target.ticket : undefined;
	};
	const dismissible = () => {
		const item = waitsForUser(entry()) ? entry().waiting : undefined;
		return item !== undefined && isDismissible(item);
	};
	const meta = () => (
		<span class={styles.meta}>
			<span class={styles.kind}>{inboxStatusLabel(entry().status)}</span>
			<span class={styles.project}>{entry().project}</span>
		</span>
	);
	return (
		<div
			class={styles.item}
			data-tone={FAILED_STATUS.has(entry().status) ? "failed" : undefined}
			data-section={entry().section}
			data-actions={ticket() || dismissible() ? "" : undefined}
		>
			<button type="button" data-control-layout="row" class={styles.row} onClick={() => props.onOpen()}>
				<strong>
					<Show when={entry().unread}>
						<span class={styles.unreadDot} role="img" aria-label={t("inbox.unread", "Unread")} />
					</Show>
					{entry().name}
				</strong>
				<Show
					when={isQuestion(entry()) || !waitsForUser(entry())}
					fallback={
						<span class={styles.end}>
							<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
								<path d="M4 1v10l5-5z" />
							</svg>
						</span>
					}
				>
					<time
						class={styles.end}
						title={entry().observed ? "First seen" : undefined}
						dateTime={new Date(entry().timeMs).toISOString()}
					>
						{age(entry().timeMs, props.now)}
					</time>
				</Show>
				<span class={isQuestion(entry()) ? styles.question : styles.preview}>
					{ticket()?.question ?? entry().preview}
				</span>
				<Show when={!dismissible()}>{meta()}</Show>
			</button>
			<Show when={waitsForUser(entry()) && entry().waiting}>
				{(item) => (
					<>
						<NativeAttentionActions item={item()} source="phone" class={styles.actions} />
						<TriggerAttentionActions item={item()} class={styles.actions} meta={meta()} inSheet />
						<QuestionTicketActions item={item()} class={`${styles.actions} ${styles.ticket}`} inSheet />
						<Show when={item().kind === "outside_request"}>
							<OutsideRequestActions item={item()} class={`${styles.actions} ${styles.answers}`} inSheet />
						</Show>
					</>
				)}
			</Show>
		</div>
	);
}
