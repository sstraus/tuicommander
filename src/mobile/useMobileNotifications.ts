import { type Accessor, createEffect, on, onCleanup } from "solid-js";
import { notificationManager } from "../notifications";
import { notificationsStore } from "../stores/notifications";
import { subscribeEvents } from "../transport";
import type { SessionInfo } from "./useSessions";

const SOUND_KEY = "tuic-mobile-sounds";

interface PrevState {
	rateLimited: boolean;
	error: string | undefined;
	completion: number;
}

/**
 * Watches session state changes and plays sounds only on the visible Sessions list.
 * Reads the sound-enabled preference from localStorage (shared with SettingsScreen).
 *
 * Completion plays once per new backend completion receipt (#3281-3a0d); the
 * backend owns the threshold, the settle delay and the remote-session mute.
 */
export function useMobileNotifications(sessions: Accessor<SessionInfo[]>, isSessionsListVisible: Accessor<boolean>) {
	const canPlaySound = () =>
		isSessionsListVisible() && document.visibilityState === "visible" && localStorage.getItem(SOUND_KEY) !== "false";
	// Establish the host baseline before refresh merges can interpret defaults as local edits.
	let disposed = false;
	let stopRemoteSync: (() => void) | undefined;
	void notificationsStore.hydrate().then(() => {
		if (!disposed) stopRemoteSync = notificationsStore.startRemoteSync();
	});
	onCleanup(() => {
		disposed = true;
		stopRemoteSync?.();
	});
	const notices = subscribeEvents({
		"mcp-toast": (payload) => {
			const notice = payload as { title?: string; sound?: string };
			if (
				notice.title === "Needs you" &&
				notice.sound === "question" &&
				document.visibilityState === "visible" &&
				localStorage.getItem(SOUND_KEY) !== "false"
			)
				void notificationManager.playQuestion();
		},
	});
	onCleanup(() => {
		void notices.then((release) => release());
	});
	const isSilenced = (session: SessionInfo) =>
		!!session.parent_session && notificationsStore.state.config.silence_remote_completions;
	const prevStates = new Map<string, PrevState>();

	createEffect(
		on(sessions, (current) => {
			// Track every transition, including those observed while playback is muted.
			const audible = canPlaySound();

			for (const s of current) {
				const state = s.state;
				if (!state) continue;

				const prev = prevStates.get(s.session_id);
				const now: PrevState = {
					rateLimited: state.rate_limited,
					error: state.last_error,
					completion: state.completion?.sequence ?? 0,
				};

				if (prev && audible && !isSilenced(s)) {
					// Rate limited: wasn't, now is
					if (!prev.rateLimited && now.rateLimited) {
						notificationManager.playWarning();
					}
					// Error: no error before, has error now
					if (!prev.error && now.error) {
						notificationManager.playError();
					}
					if (now.completion > prev.completion && !state.completion?.muted) {
						notificationManager.playCompletion();
					}
				}

				prevStates.set(s.session_id, now);
			}

			// Forget sessions that disappeared.
			for (const id of prevStates.keys()) {
				if (!current.find((s) => s.session_id === id)) prevStates.delete(id);
			}
		}),
	);
}
