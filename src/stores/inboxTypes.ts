import type { SessionInfo } from "../mobile/useSessions";
import type { RepositoryState } from "./repositories";
import type { WaitingItem } from "./waitingItems";

export interface InboxEntry {
	id: string;
	/** `answer` waits for a reply of the user; `fix` is a failure, a lost connection or a manual check. */
	section: "answer" | "fix" | "read" | "activity";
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

/** What the Inbox window reads from Rust in place of the main window's terminal and repository stores. */
export interface InboxWindowSource {
	sessions: SessionInfo[];
	/** The session list could not be read, so Activity can be incomplete. */
	failed: boolean;
	repositories: Record<string, RepositoryState>;
	/** Open the source of an entry in the main window. */
	onOpen: (id: string) => void;
}

export interface InboxStore {
	retain: (source?: MobileInboxSource) => () => void;
	/** Project the entries for the Inbox's own window. Returns the release. */
	attachWindow: (source: InboxWindowSource) => () => void;
	answerCount: () => number;
	/** Everything that waits for the user: To answer and To fix. */
	needsYouCount: () => number;
	entries: () => InboxEntry[];
	unreadCount: () => number;
	loading: () => boolean;
	failed: () => boolean;
	setRead: (id: string, read: boolean) => void;
	markAllRead: () => void;
	/** Remove these "To read" rows from the Inbox. Progress keeps them. */
	clear: (ids: string[]) => void;
}
