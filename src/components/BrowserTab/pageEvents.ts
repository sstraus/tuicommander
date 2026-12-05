/**
 * Page events that leave the canvas: popups become tabs, file choosers use the
 * native picker, downloads raise a toast (story 3249-ba34).
 */

import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { mdTabsStore } from "../../stores/mdTabs";
import { toastsStore } from "../../stores/toasts";
import { openDialog } from "../../utils/nativeDialog";
import { type BrowserEvent, browserFileChooserReply } from "./browserClient";

export interface PageEventContext {
	/** Backend id of the tab the event belongs to. */
	tabId: string | undefined;
	repoPath: string | undefined;
}

type Handled = Extract<BrowserEvent, { type: "popup" | "file_chooser" | "download" }>;

export function handlePageEvent(event: Handled, ctx: PageEventContext): void {
	switch (event.type) {
		case "popup":
			mdTabsStore.addBrowser(event.url, ctx.repoPath, event.tabId);
			return;
		case "file_chooser": {
			const tabId = ctx.tabId;
			if (!tabId) return;
			// A cancelled or failed pick must still answer, or the page's chooser stays open.
			openDialog({ multiple: true })
				.then((paths) => paths && (event.multiple ? paths : paths.slice(0, 1)))
				.catch((err) => {
					appLogger.warn("app", "browser: file picker failed", err);
					return null;
				})
				.then((paths) => browserFileChooserReply(tabId, event.id, paths?.length ? paths : null))
				.catch((err) => appLogger.warn("app", "browser: file chooser reply failed", err));
			return;
		}
		case "download":
			if (event.state === "completed") {
				toastsStore.add(t("browserTab.download.done", "Download complete"), event.path ?? event.filename, "info");
			} else if (event.state === "canceled") {
				toastsStore.add(t("browserTab.download.canceled", "Download canceled"), event.filename, "warn");
			}
			return;
	}
}
