import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { type Component, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { InboxPanel } from "../components/InboxPanel";
import type { AgentsTabHost } from "../components/InboxPanel/AgentsTab";
import { ToastContainer } from "../components/ToastContainer/ToastContainer";
import { initPanelWindow } from "../hooks/initPanelWindow";
import { openBot } from "../hooks/useWaitingItems";
import { t } from "../i18n";
import { invoke } from "../invoke";
import { useSessions } from "../mobile/useSessions";
import { closePanel, type PanelAdapter } from "../panelRouter";
import { agentsSection } from "../stores/agentsSection";
import { appLogger } from "../stores/appLogger";
import { automationsUi } from "../stores/automations";
import { globalWorkspaceStore } from "../stores/globalWorkspace";
import { inboxStore } from "../stores/inbox";
import { INBOX_TAB_EVENT, type InboxTab, inboxTab, setInboxTab } from "../stores/inboxTab";
import { remoteConnectionsStore } from "../stores/remoteConnections";
import type { RepositoryState } from "../stores/repositories";
import { terminalsStore } from "../stores/terminals";
import { toastsStore } from "../stores/toasts";
import { uiStore } from "../stores/ui";
import { waitingItemsStore } from "../stores/waitingItems";
import { subscribeEvents } from "../transport";
import { navigateToTerminal } from "../utils/navigateToTerminal";
import { createPanelSyncReceiver } from "../utils/panelSync";
import { buildTerminalFamily } from "../utils/terminalFamily";
import { type MainWindowFacts, mainWindowFacts, NO_FACTS, sessionInputs } from "./inboxAgents";

/**
 * Reads Rust itself, so it stays live while the main window is hidden. The main window supplies the few
 * facts that only it knows, and runs the actions.
 */
const DetachedInbox: Component<{ params: URLSearchParams }> = (props) => {
	const { state: mainFacts, emitAction } = createPanelSyncReceiver<MainWindowFacts>("inbox");
	const facts = () => mainFacts() ?? NO_FACTS;
	const live = useSessions();
	const [repositories, setRepositories] = createSignal<Record<string, RepositoryState>>({});
	// Not repositoriesStore.hydrate(): it also sets the hot repositories, which the main window owns.
	const loadRepositories = () =>
		invoke<{ repos?: Record<string, RepositoryState> }>("load_repositories")
			.then((loaded) => setRepositories(loaded.repos ?? {}))
			.catch((error) => appLogger.warn("panel", "Could not read the repositories for the Inbox window", error));

	onCleanup(
		inboxStore.attachWindow({
			get sessions() {
				return live.sessions();
			},
			get failed() {
				return live.error() !== null;
			},
			get repositories() {
				return repositories();
			},
			onOpen: (id) => void emitAction("open", { id }),
		}),
	);
	const inputs = createMemo(() => sessionInputs(live.sessions(), repositories(), facts()));
	const family = createMemo(() =>
		buildTerminalFamily(
			live.sessions().map((session) => ({
				id: session.session_id,
				sessionId: session.session_id,
				tuicSession: session.tuic_session,
				parentSession: session.parent_session,
			})),
		),
	);
	onCleanup(agentsSection.attachWindow({ sessions: inputs, parentOf: (id) => family().parentOf(id) }));
	const agentsHost: AgentsTabHost = {
		activeId: () => facts().activeSession,
		open: (id) => void emitAction("open-session", { id }),
		repoColor: (path) => facts().repoColors[path],
		isPromoted: (id) => facts().promoted.includes(id),
		togglePromote: (id) => void emitAction("promote", { id }),
		openBot: (id, name) => void emitAction("open-bot", { id, name }),
		openRuns: () => void emitAction("open-runs", {}),
	};
	if (props.params.get("tab") === "agents") setInboxTab("agents");
	const tabRequests = getCurrentWebviewWindow().listen<InboxTab>(INBOX_TAB_EVENT, (event) =>
		setInboxTab(event.payload),
	);
	onCleanup(() => {
		tabRequests
			.then((stop) => stop())
			.catch((error) => appLogger.warn("panel", "Inbox tab requests were not available", error));
	});
	onMount(() => {
		void initPanelWindow();
		void remoteConnectionsStore.hydrate();
		void loadRepositories();
	});
	const events = subscribeEvents({
		// The main window turns this event into repository revisions, which this window does not have.
		"repo-changed": () => waitingItemsStore.refreshSoon(),
		"repositories-changed": () => void loadRepositories(),
	});
	onCleanup(() => {
		events
			.then((stop) => stop())
			.catch((error) => appLogger.warn("panel", "Inbox window events were not available", error));
	});

	return (
		<>
			<InboxPanel
				mode="detached"
				onClose={() => void closePanel("inbox")}
				agentsHost={agentsHost}
				onTab={(tab) => void emitAction("tab", { tab })}
			/>
			{/* A failed row action reports here; the main window can be hidden. */}
			<Portal>
				<ToastContainer />
			</Portal>
		</>
	);
};

const ENTRY_WAIT_MS = 2000;

/** Run the entry's own open action here, where its tabs, dialogs and settings live. */
async function openEntry(id: string, openSettings?: (tab: string) => void): Promise<void> {
	void invoke("focus_main_window");
	const find = () => inboxStore.entries().find((entry) => entry.id === id);
	// The other window can show an entry that this one has not read yet.
	const deadline = Date.now() + ENTRY_WAIT_MS;
	while (!find() && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 100));
	const entry = find();
	if (entry) entry.open(openSettings);
	else toastsStore.add(t("inbox.entryGone", "This item is no longer in the Inbox"), "", "info");
}

export const inboxPanelAdapter: PanelAdapter = {
	id: "inbox",
	title: "Inbox",
	// Wider than 600px: below it the shared controls take their touch size.
	defaultSize: { width: 640, height: 760 },
	toggle: () => uiStore.setInboxPanelVisible(!uiStore.state.inboxPanelVisible),
	detachParams: () => ({ tab: inboxTab() }),
	onDetach: () => uiStore.setInboxPanelVisible(false),
	syncIntervalMs: 1000,
	serialize: mainWindowFacts,
	handleAction(action, data, host) {
		const { id, name, tab } = (data ?? {}) as { id?: unknown; name?: unknown; tab?: unknown };
		if (action === "tab" && (tab === "inbox" || tab === "agents")) {
			// The panel comes back on the tab that the window showed.
			setInboxTab(tab);
			return;
		}
		if (action === "open-runs") {
			void invoke("focus_main_window");
			automationsUi.openRuns({ connectionId: undefined });
			return;
		}
		if (typeof id !== "string") return;
		if (action === "open") void openEntry(id, host?.openSettings);
		else if (action === "open-bot") {
			void invoke("focus_main_window");
			openBot(id, typeof name === "string" ? name : id);
		} else if (action === "open-session") {
			void invoke("focus_main_window");
			const terminal = terminalsStore.findBySessionId(id);
			if (terminal) navigateToTerminal(terminal);
			else toastsStore.add(t("agentsTab.noTab", "This session has no tab in the main window"), "", "info");
		} else if (action === "promote") {
			const terminal = terminalsStore.findBySessionId(id);
			if (terminal) globalWorkspaceStore.togglePromote(terminal);
		}
	},
	Component: DetachedInbox,
};
