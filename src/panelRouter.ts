import { emitTo } from "@tauri-apps/api/event";
import type { Component } from "solid-js";
import { invoke } from "./invoke";
import { uiStore } from "./stores/ui";

/** What the main window offers to an action of a detached panel. */
export interface PanelActionHost {
	openSettings?: (tab: string) => void;
}

export interface PanelAdapter {
	id: string;
	title: string;
	defaultSize: { width: number; height: number };
	Component: Component<{ params: URLSearchParams }>;
	handleAction?: (action: string, data: unknown, host?: PanelActionHost) => void;
	toggle?: () => void;
	detachParams?: () => Record<string, string>;
	onDetach?: () => void;
	/**
	 * Called in the MAIN window when the panel comes home — on reattach and on
	 * the detached window being closed. A panel whose detached copy owns state
	 * the main window also caches (an AI conversation, say) has to re-read it
	 * here, or the main window keeps showing what it had before it detached.
	 */
	onReattach?: () => void;
	/** For projection panels: serializer for cross-window sync snapshots. */
	serialize?: () => unknown;
	/** Sync push interval in ms (default: no sync). Must be set alongside serialize. */
	syncIntervalMs?: number;
}

const panelRegistry: Record<string, PanelAdapter> = {};

export function registerPanel(adapter: PanelAdapter): void {
	panelRegistry[adapter.id] = adapter;
}

export function getPanelParams(): {
	isPanelMode: boolean;
	panelId: string | null;
	params: URLSearchParams;
} {
	const params = new URLSearchParams(window.location.search);
	return {
		isPanelMode: params.get("mode") === "panel",
		panelId: params.get("panel"),
		params,
	};
}

export async function detachPanel(panelId: string): Promise<void> {
	const adapter = panelRegistry[panelId];
	if (!adapter) return;
	await invoke("open_panel_window", {
		panelId,
		title: adapter.title,
		params: adapter.detachParams?.() ?? {},
		width: adapter.defaultSize.width,
		height: adapter.defaultSize.height,
	});
	uiStore.setDetached(panelId, `panel-${panelId}`);
	adapter.onDetach?.();
}

export function togglePanel(panelId: string): boolean {
	const adapter = panelRegistry[panelId];
	if (!adapter?.toggle) return false;
	focusPanelOr(panelId, () => adapter.toggle?.());
	return true;
}

/** Focus the window of a detached panel; a docked one, or one whose window is gone, goes to `dock`. */
export function focusPanelOr(panelId: string, dock: () => void): void {
	if (!uiStore.isDetached(panelId)) {
		dock();
		return;
	}
	invoke("focus_panel_window", { panelId }).catch(() => {
		uiStore.clearDetached(panelId);
		dock();
	});
}

export async function reattachPanel(panelId: string): Promise<void> {
	await emitTo("main", "panel-action", { panelId, action: "reattach", data: {} });
	await invoke("close_panel_window", { panelId });
}

export async function closePanel(panelId: string): Promise<void> {
	await invoke("close_panel_window", { panelId });
}

export { panelRegistry };
