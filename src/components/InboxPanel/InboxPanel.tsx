import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import { createMemo, createSignal, For, onCleanup, onMount, Show, untrack } from "solid-js";
import { t } from "../../i18n";
import { inboxStore, waitsForUser } from "../../stores/inbox";
import { type InboxTab, inboxTab, setInboxTab } from "../../stores/inboxTab";
import type { InboxEntry } from "../../stores/inboxTypes";
import p from "../shared/panel.module.css";
import { Button } from "../ui/Button";
import { ChevronIcon } from "../ui/ChevronIcon";
import { Input } from "../ui/Input";
import { PanelResizeHandle } from "../ui/PanelResizeHandle";
import { PanelWindowControls } from "../ui/PanelWindowControls";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Select } from "../ui/Select";
import { AgentsTab, type AgentsTabHost } from "./AgentsTab";
import s from "./InboxPanel.module.css";
import { InboxRow } from "./InboxRow";
import { inboxStatusLabel } from "./labels";

const SECTIONS = [
	{ id: "answer", title: "To answer" },
	{ id: "fix", title: "To fix" },
	{ id: "read", title: "To read" },
] as const;
const STATUSES = ["done", "answer", "message"];

export function InboxPanel(props: {
	onOpenSettings?: (tab: string) => void;
	onClose?: () => void;
	mode?: "inline" | "detached";
	/** Supplied by the detached window, which has no terminals of its own. */
	agentsHost?: AgentsTabHost;
	onTab?: (tab: InboxTab) => void;
}) {
	const mode = () => props.mode ?? "inline";
	const chooseTab = (tab: InboxTab) => {
		setInboxTab(tab);
		props.onTab?.(tab);
	};
	return (
		<aside id="inbox-panel" class={s.panel} aria-label={inboxTab() === "agents" ? "Agents" : "Inbox"}>
			<Show when={mode() === "inline"}>
				<PanelResizeHandle panelId="inbox-panel" minWidth={280} maxWidth={640} />
			</Show>
			<div class={p.header}>
				<div class={p.headerLeft}>
					<SegmentedControl
						aria-label={t("inbox.tabs", "Inbox or Agents")}
						value={inboxTab()}
						onChange={chooseTab}
						options={[
							{ id: "inbox", label: t("inbox.title", "Inbox"), badge: inboxStore.answerCount() },
							{ id: "agents", label: t("agentsSection.agents", "Agents") },
						]}
					/>
				</div>
				<div class={p.headerRight}>
					<Show when={inboxTab() === "inbox"}>
						<Button
							size="compact"
							variant="ghost"
							disabled={!inboxStore.unreadCount()}
							onClick={() => inboxStore.markAllRead()}
						>
							Mark all read
						</Button>
					</Show>
					<PanelWindowControls panelId="inbox" mode={mode()} onInlineClose={props.onClose} closeLabel="Close Inbox" />
				</div>
			</div>
			{/* Hidden, not removed: a tab change keeps the filters and a draft answer. */}
			<div class={s.tab} hidden={inboxTab() !== "inbox"}>
				<InboxEntries onOpenSettings={props.onOpenSettings} />
			</div>
			<Show when={inboxTab() === "agents"}>
				<AgentsTab host={props.agentsHost} />
			</Show>
		</aside>
	);
}

/** Only report rows are windowed. Waiting rows keep their component-owned drafts. */
function VirtualReadRows(props: {
	entries: InboxEntry[];
	scroller: HTMLDivElement;
	now: number;
	onOpenSettings?: (tab: string) => void;
}) {
	let list!: HTMLDivElement;
	let virtualizer: ReturnType<typeof createVirtualizer<HTMLDivElement, HTMLDivElement>> | undefined;
	const [scrollMargin, setScrollMargin] = createSignal(0);
	const [mounted, setMounted] = createSignal(false);
	const [focusedId, setFocusedId] = createSignal<string>();
	const rows = new Map<string, HTMLDivElement>();
	let disposed = false;
	let focusFrame = 0;
	const order = createMemo<{ id: string; unread: boolean }[]>((previous) => {
		const next = props.entries.map(({ id, unread }) => ({ id, unread }));
		if (
			previous &&
			(previous.length !== next.length || previous.some((entry, index) => entry.id !== next[index]?.id))
		) {
			// A changed read state moves its own row; retain an unchanged visible neighbour instead.
			const nextById = new Map(next.map((entry) => [entry.id, entry]));
			const anchor = untrack(() => {
				const top = props.scroller.scrollTop;
				const height = props.scroller.clientHeight;
				if (!height || top < scrollMargin()) return;
				const item = virtualizer?.getVirtualItems().find((item) => {
					const entry = previous[item.index];
					return (
						item.end > top && item.start < top + height && entry && nextById.get(entry.id)?.unread === entry.unread
					);
				});
				return item ? { id: previous[item.index].id, within: top - item.start } : undefined;
			});
			if (anchor) {
				queueMicrotask(() => {
					if (disposed) return;
					const index = ids().indexOf(anchor.id);
					const offset = index >= 0 ? virtualizer?.getOffsetForIndex(index, "start") : undefined;
					if (offset) virtualizer?.scrollToOffset(offset[0] + anchor.within);
				});
			}
		}
		return next;
	});
	const ids = createMemo(() => order().map((entry) => entry.id));
	const byId = createMemo(() => new Map(props.entries.map((entry) => [entry.id, entry])));
	const itemKey = createMemo(() => {
		const keys = ids();
		return (index: number) => keys[index];
	});
	const extractRange = createMemo(() => {
		const focused = ids().indexOf(focusedId() ?? "");
		return (range: Parameters<typeof defaultRangeExtractor>[0]) => {
			const indexes = defaultRangeExtractor(range);
			return focused < 0 ? indexes : [...new Set([...indexes, focused])].sort((a, b) => a - b);
		};
	});
	virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
		get count() {
			return ids().length;
		},
		// The parent ref exists before its template is inserted into the document.
		getScrollElement: () => (mounted() ? props.scroller : null),
		estimateSize: () => 49,
		initialOffset: () => props.scroller.scrollTop,
		overscan: 4,
		get getItemKey() {
			return itemKey();
		},
		get scrollMargin() {
			return scrollMargin();
		},
		get rangeExtractor() {
			return extractRange();
		},
	});
	const virtualRows = virtualizer;
	const items = createMemo(() => new Map(virtualRows.getVirtualItems().map((item) => [String(item.key), item])));
	onMount(() => {
		setMounted(true);
		let previous: number | undefined;
		const updateOffset = () => {
			if (!props.scroller.clientHeight) return;
			const offset =
				list.getBoundingClientRect().top - props.scroller.getBoundingClientRect().top + props.scroller.scrollTop;
			if (previous === offset) return;
			const old = previous;
			previous = offset;
			setScrollMargin(offset);
			if (old !== undefined && props.scroller.scrollTop >= old) {
				virtualRows.scrollToOffset(props.scroller.scrollTop + offset - old);
			}
		};
		updateOffset();
		// Observe the shared scroller's sections, including a To fix section added later.
		const resize = new ResizeObserver(updateOffset);
		const observeSections = () => {
			resize.disconnect();
			resize.observe(props.scroller);
			for (const child of props.scroller.children) resize.observe(child);
			updateOffset();
		};
		const sections = new MutationObserver(observeSections);
		sections.observe(props.scroller, { childList: true });
		observeSections();
		onCleanup(() => {
			resize.disconnect();
			sections.disconnect();
		});
	});
	onCleanup(() => {
		disposed = true;
		cancelAnimationFrame(focusFrame);
	});
	const focusRow = (index: number, last = false) => {
		const id = ids()[index];
		if (!id) return;
		setFocusedId(id);
		virtualRows.scrollToIndex(index, { align: "auto" });
		cancelAnimationFrame(focusFrame);
		const focus = () => {
			const buttons = rows.get(id)?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
			const button = last ? buttons?.[buttons.length - 1] : buttons?.[0];
			button?.focus({ preventScroll: true });
			return Boolean(button);
		};
		if (!focus()) focusFrame = requestAnimationFrame(focus);
	};
	return (
		<div
			ref={list}
			style={{ height: `${virtualRows.getTotalSize()}px`, position: "relative" }}
			onFocusOut={(event) => {
				if (!list.contains(event.relatedTarget as Node | null)) setFocusedId(undefined);
			}}
			onKeyDown={(event) => {
				if (event.altKey || event.ctrlKey || event.metaKey) return;
				const row = (event.target as HTMLElement).closest<HTMLDivElement>("[data-inbox-read-id]");
				if (!row) return;
				const index = ids().indexOf(row.dataset.inboxReadId ?? "");
				let next: number | undefined;
				if (event.key === "ArrowDown") next = index + 1;
				if (event.key === "ArrowUp") next = index - 1;
				if (event.key === "Home") next = 0;
				if (event.key === "End") next = ids().length - 1;
				if (event.key === "Tab") {
					const buttons = Array.from(row.querySelectorAll("button:not(:disabled)"));
					if (event.target === (event.shiftKey ? buttons[0] : buttons.at(-1))) next = index + (event.shiftKey ? -1 : 1);
				}
				if (next === undefined || next < 0 || next >= ids().length) return;
				event.preventDefault();
				focusRow(next, event.key === "Tab" && event.shiftKey);
			}}
		>
			<For each={[...items().keys()]}>
				{(id) => (
					<div
						data-inbox-read-id={id}
						data-index={items().get(id)?.index}
						ref={(element) => {
							rows.set(id, element);
							element.dataset.index = String(items().get(id)?.index);
							// A ref runs before insertion; a synchronous measurement would cache zero.
							onMount(() => virtualRows.measureElement(element));
							onCleanup(() => {
								rows.delete(id);
							});
						}}
						onFocusIn={() => setFocusedId(id)}
						style={{
							position: "absolute",
							top: `${(items().get(id)?.start ?? 0) - scrollMargin()}px`,
							left: "0",
							width: "100%",
						}}
					>
						<Show when={byId().get(id)}>
							{(entry) => <InboxRow entry={entry()} now={props.now} onOpenSettings={props.onOpenSettings} />}
						</Show>
					</div>
				)}
			</For>
		</div>
	);
}

function InboxEntries(props: { onOpenSettings?: (tab: string) => void }) {
	const [scroller, setScroller] = createSignal<HTMLDivElement>();
	const [query, setQuery] = createSignal("");
	const [agent, setAgent] = createSignal("");
	const [unreadOnly, setUnreadOnly] = createSignal(false);
	const [status, setStatus] = createSignal("");
	const [collapsed, setCollapsed] = createSignal<Record<string, boolean>>({});
	const [now, setNow] = createSignal(Date.now());
	let release: (() => void) | undefined;
	let timer: ReturnType<typeof setInterval> | undefined;
	onMount(() => {
		release = inboxStore.retain();
		timer = setInterval(() => setNow(Date.now()), 60_000);
	});
	onCleanup(() => {
		release?.();
		clearInterval(timer);
	});
	const agents = createMemo(() =>
		[
			...new Set([
				...inboxStore
					.entries()
					.filter((entry) => waitsForUser(entry) || (entry.section === "read" && entry.unread))
					.map((entry) => entry.name),
				...(agent() ? [agent()] : []),
			]),
		].sort(),
	);
	// Several kinds share one name: each name is listed once and selects all of them.
	const listed = () => inboxStore.entries().filter((entry) => entry.section !== "activity");
	const statuses = createMemo(() => [
		...new Set(
			[...STATUSES, ...listed().map((entry) => entry.status), ...(status() ? [status()] : [])].map(inboxStatusLabel),
		),
	]);
	const filtered = () => Boolean(query().trim() || agent() || unreadOnly() || status());
	const visible = createMemo(() => {
		const search = query().trim().toLocaleLowerCase();
		return listed().filter((entry) => {
			if (agent() && entry.name !== agent()) return false;
			if (search && !`${entry.name} ${entry.project} ${entry.preview}`.toLocaleLowerCase().includes(search))
				return false;
			if (unreadOnly() && !(entry.section === "read" && entry.unread)) return false;
			if (!status()) return true;
			if (status() === inboxStatusLabel("message") && entry.section === "read" && entry.status === "question")
				return true;
			return inboxStatusLabel(entry.status) === status();
		});
	});
	// Background invalidations keep the last projection visible. Inserting a
	// loading notice into the scroller on every refresh moves its scroll anchor.
	const initialLoading = createMemo((pending) => pending && inboxStore.loading(), true);
	const settled = () => !initialLoading() && !inboxStore.failed();
	const allRead = () => settled() && !filtered() && inboxStore.unreadCount() === 0;
	const nothingWaiting = () => !inboxStore.entries().some(waitsForUser);

	return (
		<>
			<div class={s.search}>
				<svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
					<path d="M6.5 1a5.5 5.5 0 0 1 4.4 8.8l4 4-1.1 1.1-4-4A5.5 5.5 0 1 1 6.5 1Zm0 1.4a4.1 4.1 0 1 0 0 8.2 4.1 4.1 0 0 0 0-8.2Z" />
				</svg>
				<Input
					compact
					type="search"
					aria-label="Search Inbox"
					placeholder="Search agents, projects, messages"
					value={query()}
					onInput={(event) => setQuery(event.currentTarget.value)}
				/>
			</div>
			<div class={s.filters}>
				<Select
					compact
					aria-label="Filter by agent or bot"
					value={agent()}
					onChange={(event) => setAgent(event.currentTarget.value)}
				>
					<option value="">All agents and bots</option>
					<For each={agents()}>{(name) => <option value={name}>{name}</option>}</For>
				</Select>
				<div class={s.statusFilters}>
					<SegmentedControl
						aria-label="Filter by read state"
						value={unreadOnly() ? "unread" : "all"}
						onChange={(value) => setUnreadOnly(value === "unread")}
						options={[
							{ id: "all", label: "All" },
							{ id: "unread", label: "Unread" },
						]}
					/>
					<Select
						compact
						aria-label="Filter by status"
						value={status()}
						onChange={(event) => setStatus(event.currentTarget.value)}
					>
						<option value="">All statuses</option>
						<For each={statuses()}>{(label) => <option value={label}>{label}</option>}</For>
					</Select>
				</div>
			</div>
			<div ref={setScroller} class={s.body} style={{ "overflow-anchor": "none" }} aria-busy={Boolean(initialLoading())}>
				<Show when={initialLoading()}>
					<p class={s.notice} role="status">
						Loading Inbox…
					</p>
				</Show>
				<Show when={inboxStore.failed()}>
					<p class={s.notice} role="alert">
						Some Inbox sources could not be loaded. Available entries are shown; missing entries are not resolved.
					</p>
				</Show>
				<Show when={allRead() && nothingWaiting()}>
					<div class={s.empty} role="status">
						<strong>All read</strong>
						<span>Nothing needs you. New answers and results will appear here.</span>
					</div>
				</Show>
				<For each={SECTIONS}>
					{(group) => {
						const entries = createMemo(() =>
							visible()
								.filter((entry) => entry.section === group.id)
								.sort((a, b) => (group.id === "read" ? Number(b.unread) - Number(a.unread) : 0) || b.timeMs - a.timeMs),
						);
						// Key rows by their durable entry IDs: a store refresh must not
						// discard a draft answer on an otherwise unchanged waiting item.
						const byId = createMemo(() => new Map(entries().map((entry) => [entry.id, entry])));
						return (
							<Show when={group.id !== "fix" || entries().length > 0}>
								<section aria-label={group.title}>
									<div class={s.groupRow}>
										<button
											type="button"
											data-control-layout="row"
											class={s.group}
											aria-expanded={!collapsed()[group.id]}
											aria-controls={`inbox-${group.id}`}
											onClick={() => setCollapsed((previous) => ({ ...previous, [group.id]: !previous[group.id] }))}
										>
											<span class={s.chevron} data-expanded={!collapsed()[group.id]}>
												<ChevronIcon />
											</span>
											{group.title}
											<span class={s.count}>
												{group.id === "read"
													? `${entries().filter((entry) => entry.unread).length} unread`
													: entries().length}
											</span>
										</button>
										<Show when={group.id === "read" && entries().length > 0}>
											<Button
												size="compact"
												variant="ghost"
												title={t("inbox.clearHint", "Remove these entries from the Inbox. Progress keeps them.")}
												onClick={() => inboxStore.clear(entries().map((entry) => entry.id))}
											>
												{filtered() ? t("inbox.clearShown", "Clear shown") : t("inbox.clearAll", "Clear all")}
											</Button>
										</Show>
									</div>
									<Show when={!collapsed()[group.id]}>
										<div id={`inbox-${group.id}`}>
											<Show when={group.id === "read" && allRead()}>
												<div class={s.allRead}>All read</div>
											</Show>
											<Show
												when={group.id === "read"}
												fallback={
													<For each={[...byId().keys()]}>
														{(id) => (
															<Show when={byId().get(id)}>
																{(entry) => (
																	<InboxRow onOpenSettings={props.onOpenSettings} entry={entry()} now={now()} />
																)}
															</Show>
														)}
													</For>
												}
											>
												<Show when={scroller()}>
													{(element) => (
														<VirtualReadRows
															entries={entries()}
															scroller={element()}
															now={now()}
															onOpenSettings={props.onOpenSettings}
														/>
													)}
												</Show>
											</Show>
											<Show when={settled() && !entries().length && !(group.id === "read" && allRead())}>
												<p class={s.notice}>
													{filtered()
														? "No matching entries"
														: group.id === "answer"
															? "Nothing waiting for an answer"
															: "No matching entries"}
												</p>
											</Show>
										</div>
									</Show>
								</section>
							</Show>
						);
					}}
				</For>
			</div>
		</>
	);
}
