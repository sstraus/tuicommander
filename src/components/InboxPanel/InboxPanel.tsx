import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { inboxStore } from "../../stores/inbox";
import p from "../shared/panel.module.css";
import { Button } from "../ui/Button";
import { ChevronIcon } from "../ui/ChevronIcon";
import { Input } from "../ui/Input";
import { PanelResizeHandle } from "../ui/PanelResizeHandle";
import { Select } from "../ui/Select";
import s from "./InboxPanel.module.css";
import { InboxRow } from "./InboxRow";
import { inboxStatusLabel } from "./labels";

const SECTIONS = [
	{ id: "answer", title: "To answer" },
	{ id: "read", title: "To read" },
	{ id: "activity", title: "Activity" },
] as const;
const STATUSES = ["all", "unread", "done", "answer", "message", "working", "queued", "waiting"];

export function InboxPanel(props: { onOpenSettings?: (tab: string) => void; onClose: () => void }) {
	const [query, setQuery] = createSignal("");
	const [agent, setAgent] = createSignal("");
	const [status, setStatus] = createSignal("all");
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
		[...new Set([...inboxStore.entries().map((entry) => entry.name), ...(agent() ? [agent()] : [])])].sort(),
	);
	const statuses = createMemo(() => [
		...new Set([...STATUSES, ...inboxStore.entries().map((entry) => entry.status), status()]),
	]);
	const filtered = () => Boolean(query().trim() || agent() || status() !== "all");
	const visible = createMemo(() => {
		const search = query().trim().toLocaleLowerCase();
		return inboxStore.entries().filter((entry) => {
			if (agent() && entry.name !== agent()) return false;
			if (search && !`${entry.name} ${entry.project} ${entry.preview}`.toLocaleLowerCase().includes(search))
				return false;
			if (status() === "all") return true;
			if (status() === "unread") return entry.section === "read" && entry.unread;
			if (status() === "message" && entry.section === "read" && entry.status === "question") return true;
			return entry.status === status();
		});
	});
	const settled = () => !inboxStore.loading() && !inboxStore.failed();
	const allRead = () => settled() && !filtered() && inboxStore.unreadCount() === 0;
	const nothingWaiting = () => !inboxStore.entries().some((entry) => entry.section === "answer");

	return (
		<aside id="inbox-panel" class={s.panel} aria-label="Inbox">
			<PanelResizeHandle panelId="inbox-panel" minWidth={280} maxWidth={640} />
			<div class={p.header}>
				<div class={p.headerLeft}>
					<span class={p.title}>Inbox</span>
				</div>
				<div class={p.headerRight}>
					<Button
						size="compact"
						variant="ghost"
						disabled={!inboxStore.unreadCount()}
						onClick={() => inboxStore.markAllRead()}
					>
						Mark all read
					</Button>
					<Button shape="icon" variant="ghost" aria-label="Close Inbox" title="Close Inbox" onClick={props.onClose}>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="m4 3 4 4 4-4 1 1-4 4 4 4-1 1-4-4-4 4-1-1 4-4-4-4 1-1Z" />
						</svg>
					</Button>
				</div>
			</div>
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
				<div class={s.chips} role="group" aria-label="Filter by status">
					<For each={statuses()}>
						{(value) => (
							<Button size="compact" variant="ghost" aria-pressed={status() === value} onClick={() => setStatus(value)}>
								{inboxStatusLabel(value)}
							</Button>
						)}
					</For>
				</div>
			</div>
			<div class={s.body} aria-busy={inboxStore.loading()}>
				<Show when={inboxStore.loading()}>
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
							<section aria-label={group.title}>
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
								<Show when={!collapsed()[group.id]}>
									<div id={`inbox-${group.id}`}>
										<Show when={group.id === "read" && allRead()}>
											<div class={s.allRead}>All read</div>
										</Show>
										<For each={[...byId().keys()]}>
											{(id) => (
												<Show when={byId().get(id)}>
													{(entry) => <InboxRow onOpenSettings={props.onOpenSettings} entry={entry()} now={now()} />}
												</Show>
											)}
										</For>
										<Show when={settled() && !entries().length && !(group.id === "read" && allRead())}>
											<p class={s.notice}>
												{filtered()
													? "No matching entries"
													: group.id === "answer"
														? "Nothing waiting for an answer"
														: group.id === "activity"
															? "No activity"
															: "No matching entries"}
											</p>
										</Show>
									</div>
								</Show>
							</section>
						);
					}}
				</For>
			</div>
		</aside>
	);
}
