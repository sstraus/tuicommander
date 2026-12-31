import type { JSX } from "solid-js";
import { createMarkdownDocumentPanelAdapter } from "./panelAdapters/markdownDocument";
import { getPanelParams, panelRegistry } from "./panelRouter";
import { markdownDocumentTabId } from "./utils/markdownDocumentPanelId";

export function renderPanelMode(): JSX.Element | null {
	const { isPanelMode, panelId, params } = getPanelParams();
	if (!isPanelMode || !panelId) return null;

	const markdownTabId = markdownDocumentTabId(panelId);
	if (markdownTabId && (params.get("tabId") !== markdownTabId || !params.get("filePath"))) {
		return (
			<div id="app" class="panel-mode">
				Invalid Markdown document
			</div>
		);
	}
	const adapter =
		panelRegistry[panelId] ?? (markdownTabId ? createMarkdownDocumentPanelAdapter(markdownTabId) : undefined);
	if (!adapter) return null;

	return (
		<div id="app" class={`panel-mode panel-${panelId}`}>
			<adapter.Component params={params} />
		</div>
	);
}
