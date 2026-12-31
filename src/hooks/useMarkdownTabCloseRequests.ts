import { onCleanup } from "solid-js";
import type { MarkdownTabHandle } from "../components/MarkdownTab/MarkdownTab";
import { listen } from "../invoke";
import { appLogger } from "../stores/appLogger";
import { mdTabsStore } from "../stores/mdTabs";
import { uiStore } from "../stores/ui";
import { rpc } from "../transport";
import { markdownDocumentPanelId } from "../utils/markdownDocumentPanelId";

/** Only the owning desktop can inspect retained document work and close its tab. */
export function useMarkdownTabCloseRequests(closeTab: (id: string) => Promise<void>): void {
	const subscription = listen<{ request_id: string; tab_ids: string[]; expires_at_ms: number }>(
		"open-markdown-tab-close-requested",
		async ({ payload }) => {
			const { request_id: requestId, tab_ids: ids } = payload;
			if (Date.now() >= payload.expires_at_ms) return;
			let reason: string | null = null;
			try {
				for (const id of ids) {
					if (mdTabsStore.get(id)?.type !== "file") {
						reason = "This Markdown tab is no longer open on the desktop.";
					} else if (uiStore.isDetached(markdownDocumentPanelId(id))) {
						reason = "This document is open in another desktop window. Close it there.";
					} else {
						reason = mdTabsStore.getHandle<MarkdownTabHandle>(id)?.closeBlockReason() ?? null;
					}
					if (reason) break;
				}
				if (!reason) {
					for (const id of ids) await closeTab(id);
				}
			} catch {
				reason = "The desktop could not close this Markdown tab.";
			}
			try {
				await rpc("resolve_open_markdown_tab_close", { requestId, reason });
			} catch (error) {
				appLogger.warn("app", "Could not answer Markdown close request", error);
			}
		},
	);
	subscription.catch((error) => appLogger.error("app", "Could not listen for Markdown close requests", error));
	onCleanup(() => void subscription.then((stop) => stop()).catch(() => {}));
}
