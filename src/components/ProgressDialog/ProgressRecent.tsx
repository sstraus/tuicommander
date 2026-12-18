import { type Component, createMemo, createResource, createSignal, For, Show } from "solid-js";
import { invoke } from "../../invoke";
import type { ProgressEntry, ProgressKind } from "../../stores/progress";
import { progressStore } from "../../stores/progress";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { formatRelativeTime } from "../../utils/time";
import { SegmentedControl } from "../ui/SegmentedControl";
import { KindIcon } from "./KindIcon";
import s from "./ProgressDialog.module.css";

type RecentEntry = ProgressEntry & { unread: boolean };

const KIND_OPTIONS = [
	{ id: "", label: "All" },
	{ id: "blocked", label: "Blocked" },
	{ id: "question", label: "Questions" },
	{ id: "done", label: "Done" },
	{ id: "answer", label: "Answers" },
] as const;

/** "Today", "Yesterday" or the local date: the heading a row is grouped under. */
function dayLabel(ms: number, now = new Date()): string {
	const day = new Date(ms);
	const startOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
	const days = Math.round((startOf(now) - startOf(day)) / 86_400_000);
	if (days <= 0) return "Today";
	if (days === 1) return "Yesterday";
	return day.toLocaleDateString();
}

/** Every project's newest entries for the user; a click opens the project and terminal. */
export const ProgressRecent: Component<{ revision: unknown; onOpen?: () => void }> = (props) => {
	const [kind, setKind] = createSignal<ProgressKind | "">("");
	const [unreadOnly, setUnreadOnly] = createSignal(false);
	const [entries] = createResource(
		() => ({ kind: kind(), unreadOnly: unreadOnly(), revision: props.revision }),
		({ kind, unreadOnly }) =>
			invoke<RecentEntry[]>("progress_recent", {
				input: { ...(kind ? { kind } : {}), unreadOnly, limit: 100 },
			}),
	);
	/** Reading an errored resource rethrows, so every read goes through this guard. */
	const rows = () => (entries.error ? [] : (entries() ?? []));
	const projectName = (path: string) =>
		repositoriesStore.get(path)?.displayName ?? path.split(/[\\/]/).filter(Boolean).pop() ?? path;

	const openEntry = (entry: RecentEntry) => {
		progressStore.open(entry.project, entry.ptyId ?? null);
		props.onOpen?.();
		const terminalId = entry.ptyId ? terminalsStore.findBySessionId(entry.ptyId) : null;
		// Loaded on click: navigation pulls in the pane and tab stores.
		if (terminalId) void import("../../utils/navigateToTerminal").then((m) => m.navigateToTerminal(terminalId));
	};

	/** The live terminal's name, else the agent the journal recorded. */
	const agentLabel = (entry: RecentEntry) => {
		const terminalId = entry.ptyId ? terminalsStore.findBySessionId(entry.ptyId) : undefined;
		return (terminalId && terminalsStore.get(terminalId)?.name) || entry.agentName;
	};
	/** Rows with the day heading to draw above each, or null within a day. */
	const grouped = createMemo(() => {
		const now = new Date();
		let previous = "";
		return rows().map((entry) => {
			const day = dayLabel(entry.createdAtMs, now);
			const heading = day === previous ? null : day;
			previous = day;
			return { entry, heading };
		});
	});

	return (
		<>
			<div class={s.toolbar}>
				<SegmentedControl
					aria-label="Kind"
					options={KIND_OPTIONS}
					value={kind()}
					onChange={(id) => setKind(id as ProgressKind | "")}
				/>
				<span class={s.spacer} />
				<label class={s.filter}>
					<input type="checkbox" checked={unreadOnly()} onChange={(e) => setUnreadOnly(e.currentTarget.checked)} />
					Unread only
				</label>
			</div>
			<div class={s.list}>
				<Show when={entries.error}>
					<p class={s.error}>{String(entries.error)}</p>
				</Show>
				<Show
					when={rows().length > 0}
					fallback={<p class={s.empty}>{entries.loading ? "Loading…" : "Nothing here."}</p>}
				>
					<For each={grouped()}>
						{({ entry, heading }) => (
							<>
								<Show when={heading}>
									<div class={s.dayHeading}>{heading}</div>
								</Show>
								<button
									type="button"
									data-control-layout="row"
									class={s.recentRow}
									data-kind={entry.type}
									data-unread={entry.unread}
									onClick={() => openEntry(entry)}
								>
									<KindIcon kind={entry.type} />
									<span class={s.recentBody}>
										<span class={s.recentWho}>
											<span class={s.recentProject}>{projectName(entry.project)}</span>
											<Show when={agentLabel(entry)}>{(agent) => <span class={s.recentAgent}>· {agent()}</span>}</Show>
										</span>
										<span class={s.recentText}>{entry.text}</span>
									</span>
									<span class={s.recentSide}>
										<time>{formatRelativeTime(entry.createdAtMs, { showDateFallback: true })}</time>
										<Show when={entry.unread}>
											<span class={s.unreadDot} aria-label="Unread" />
										</Show>
									</span>
								</button>
							</>
						)}
					</For>
				</Show>
			</div>
		</>
	);
};
