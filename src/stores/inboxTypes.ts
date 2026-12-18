import type { SessionInfo } from "../mobile/useSessions";
import type { WaitingItem } from "./waitingItems";

export interface InboxEntry {
	id: string;
	section: "answer" | "read" | "activity";
	name: string;
	bot: boolean;
	project: string;
	status: string;
	timeMs: number;
	observed?: boolean;
	preview: string;
	unread: boolean;
	waiting?: WaitingItem;
	open: (openSettings?: (tab: string) => void) => void;
}

export interface MobileInboxSource {
	sessions: SessionInfo[];
	onNavigate: (id: string) => void;
	onProgress?: () => void;
	onSettings?: () => void;
}

export interface InboxStore {
	retain: (source?: MobileInboxSource) => () => void;
	answerCount: () => number;
	entries: () => InboxEntry[];
	unreadCount: () => number;
	loading: () => boolean;
	failed: () => boolean;
	setRead: (id: string, read: boolean) => void;
	markAllRead: () => void;
}
