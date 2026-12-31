import { emitTo } from "@tauri-apps/api/event";
import { createSignal } from "solid-js";
import { focusPanelOr } from "../panelRouter";
import { appLogger } from "./appLogger";
import { uiStore } from "./ui";

/** The two tabs of the right panel, docked or in its own window. */
export type InboxTab = "inbox" | "agents";

/** Window event that asks the detached panel for a tab. */
export const INBOX_TAB_EVENT = "inbox-tab";

const [inboxTab, setInboxTab] = createSignal<InboxTab>("inbox");

export { inboxTab, setInboxTab };

/** Show a tab. `toggle` closes the docked panel when it already shows that tab. */
export function openInboxTab(tab: InboxTab, toggle = false): void {
	const shown = !uiStore.isDetached("inbox") && uiStore.state.inboxPanelVisible && inboxTab() === tab;
	setInboxTab(tab);
	if (uiStore.isDetached("inbox"))
		emitTo("panel-inbox", INBOX_TAB_EVENT, tab).catch((error: unknown) =>
			appLogger.warn("panel", "Could not change the tab of the Inbox window", { error: String(error) }),
		);
	focusPanelOr("inbox", () => uiStore.setInboxPanelVisible(!(toggle && shown)));
}
