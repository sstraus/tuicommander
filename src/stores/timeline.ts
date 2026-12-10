import { createSignal } from "solid-js";
import { invoke } from "../invoke";
import { appLogger } from "./appLogger";

export const TIMELINE_FILTERS = ["all", "agents", "workflows", "git", "plugins"] as const;
export type TimelineFilter = (typeof TIMELINE_FILTERS)[number];

export interface TimelineLink {
	/** `terminal` (session id), `workflow-run` (run id) or `url`. */
	kind: string;
	target: string;
}

/** One bell row, shaped and filtered by the backend (`timeline_list`). */
export interface TimelineEvent {
	id: string;
	tsMs: number;
	category: string;
	kind: string;
	title: string;
	text: string;
	detail?: string;
	repoPath?: string;
	link?: TimelineLink;
	/** Live step progress of a running workflow run. */
	run?: { done: number; total: number; step: string };
	runId?: string;
}

export type NewTimelineEvent = Pick<
	TimelineEvent,
	"category" | "kind" | "title" | "text" | "detail" | "repoPath" | "link"
> & {
	/** Derived from the event, never from the clock or this client: every client that
	 *  observes the event sends the same key and the backend keeps one row. */
	dedupKey?: string;
};

/** History and system rows only; the sidebar Agents section owns live state. */
export function recordTimelineEvent(event: NewTimelineEvent): void {
	invoke("timeline_record", { event })
		.then(() => {
			if (event.category === "system" && event.kind === "system-error") void timelineStore.refreshBadge();
		})
		.catch((error) => appLogger.debug("store", "timeline_record failed", error));
}

export function isSystemError(event: TimelineEvent): boolean {
	return event.category === "system" && event.kind === "system-error";
}

function createTimelineStore() {
	const [events, setEvents] = createSignal<TimelineEvent[]>([]);
	const [pendingErrors, setPendingErrors] = createSignal(0);
	const [error, setError] = createSignal<string | null>(null);
	let latest = 0;
	let latestBadge = 0;

	async function refreshBadge(): Promise<void> {
		const request = ++latestBadge;
		try {
			const reply = await invoke<{ pendingErrors: number }>("timeline_list", { query: { badgeOnly: true } });
			if (request === latestBadge && typeof reply?.pendingErrors === "number") setPendingErrors(reply.pendingErrors);
		} catch (err) {
			appLogger.debug("store", "Timeline badge refresh failed", err);
		}
	}

	async function acknowledge(event: TimelineEvent): Promise<void> {
		if (!isSystemError(event)) return;
		try {
			await invoke("timeline_acknowledge", { id: Number(event.id.slice("evt:".length)) });
			await refreshBadge();
		} catch (err) {
			appLogger.warn("store", "Timeline acknowledgment failed", err);
		}
	}

	async function refresh(filter: TimelineFilter, repoPath: string | null, query: string): Promise<void> {
		const request = ++latest;
		try {
			const reply = await invoke<{ events: TimelineEvent[] }>("timeline_list", {
				query: {
					...(filter === "all" ? {} : { category: filter }),
					...(repoPath ? { repoPath } : {}),
					...(query.trim() ? { query } : {}),
				},
			});
			// A slower earlier answer must not overwrite a newer filter's rows.
			if (request !== latest) return;
			setEvents(reply.events);
			setError(null);
		} catch (err) {
			if (request !== latest) return;
			setError(String(err));
			appLogger.warn("store", "timeline_list failed", err);
		}
	}

	return { events, error, refresh, pendingErrors, refreshBadge, acknowledge };
}

export const timelineStore = createTimelineStore();
