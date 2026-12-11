import { type Component, createEffect, createMemo, For, type JSX, lazy, Show, Suspense } from "solid-js";
import noTuiOpenImg from "../assets/no-tui-open.png";
import { useFileDrop } from "../hooks/useFileDrop";
import { diffTabsStore } from "../stores/diffTabs";
import { editorTabsStore } from "../stores/editorTabs";
import { mdTabsStore } from "../stores/mdTabs";
import { paneLayoutStore } from "../stores/paneLayout";
import { repoSettingsStore } from "../stores/repoSettings";
import { repositoriesStore } from "../stores/repositories";
import { settingsStore } from "../stores/settings";
import { terminalsStore } from "../stores/terminals";
import { uiStore } from "../stores/ui";
import { markdownDocumentPanelId } from "../utils/markdownDocumentPanelId";
import { shouldAutoSubmitSuggestion } from "../utils/sendCommand";
import { sendTextToSession } from "../utils/sendToActiveTerminal";
import { CodeEditorTabHost } from "./CodeEditorPanel/CodeEditorTabHost";
import { PaneNodeView } from "./PaneTree/PaneTree";
import SuggestOverlay from "./SuggestOverlay/SuggestOverlay";
import { MdTabContent } from "./shared/MdTabContent";
import { Terminal } from "./Terminal";
import s from "./TerminalArea.module.css";
import TipOfTheDay from "./TipOfTheDay/TipOfTheDay";

const DiffTab = lazy(() => import("./DiffTab/DiffTab").then((module) => ({ default: module.DiffTab })));

export interface TerminalAreaProps {
	onTerminalFocus: (id: string) => void;
	onOpenSettings?: (tab?: string) => void;
	onCloseTab: (id: string) => void;
	onOpenFilePath: (path: string, line?: number, col?: number) => void;
	onContextMenu: (e: MouseEvent) => void;
	onCwdChange?: (id: string, cwd: string) => void;
	onNewTerminal?: (groupId: string) => void;
	children?: JSX.Element;
}

/** Renders suggested follow-up actions for the active terminal. */
const SuggestOverlayContainer: Component = () => {
	const active = () => terminalsStore.getActive();
	const actions = () => active()?.suggestedActions;
	const activeId = () => terminalsStore.state.activeId;
	const dismissed = () => active()?.suggestDismissed;
	return (
		<Show when={active()?.viewMode !== "chat" && actions()?.length && !dismissed()}>
			{(() => {
				// Capture terminal ID at render time so dismiss always targets the right terminal
				const capturedId = activeId()!;
				const capturedSid = active()?.sessionId ?? null;
				return (
					<SuggestOverlay
						items={actions()!}
						onSelect={async (text) => {
							terminalsStore.dismissSuggestedActions(capturedId);
							if (capturedSid) {
								// OSC 7770 `suggest=` is emittable by any (untrusted) output; withhold
								// auto-Enter for metacharacter-bearing chips on a SHELL so a click cannot
								// silently execute a chained/redirected command. On an AGENT a chip is
								// just prompt text and must submit — see shouldAutoSubmitSuggestion.
								const agentType = terminalsStore.getAgentTypeForSession(capturedSid);
								await sendTextToSession(capturedSid, text, shouldAutoSubmitSuggestion(agentType, text));
							}
						}}
						onDismiss={() => {
							terminalsStore.dismissSuggestedActions(capturedId);
						}}
					/>
				);
			})()}
		</Show>
	);
};

export const TerminalArea: Component<TerminalAreaProps> = (props) => {
	const { isDragging, attachTo } = useFileDrop();

	const hasActiveOrphan = createMemo(() => {
		if (!paneLayoutStore.isSplit()) return false;
		const ids = [
			terminalsStore.state.activeId,
			diffTabsStore.state.activeId,
			mdTabsStore.state.activeId,
			editorTabsStore.state.activeId,
		];
		return ids.some((id) => id && !paneLayoutStore.getGroupForTab(id));
	});

	// When a non-terminal tab becomes active, release focus from xterm's textarea.
	// On macOS WKWebView, wheel events follow focus rather than cursor position,
	// so xterm retains focus (even inside display:none) and captures wheel events.
	// A simple blur() releases it, allowing normal cursor-position wheel routing.
	createEffect(() => {
		const hasFocus =
			mdTabsStore.state.activeId !== null ||
			diffTabsStore.state.activeId !== null ||
			editorTabsStore.state.activeId !== null;
		if (hasFocus) {
			(document.activeElement as HTMLElement | null)?.blur();
		}
	});

	const openTerminalMenu = (e: MouseEvent) => {
		// The split pane still sees the event to activate its group, but the Browser tab owns its menu.
		if (e.target instanceof Element && e.target.closest("[data-browser-tab]")) return;
		props.onContextMenu(e);
	};

	return (
		<div id="terminal-container">
			<div id="terminal-panes" ref={attachTo} onContextMenu={openTerminalMenu}>
				{/* Empty state when no tabs are open and no split active */}
				<Show
					when={
						!paneLayoutStore.isSplit() &&
						!terminalsStore.state.activeId &&
						!diffTabsStore.state.activeId &&
						!mdTabsStore.state.activeId &&
						!editorTabsStore.state.activeId
					}
				>
					<div class={s.emptyState}>
						<img src={noTuiOpenImg} alt="No TUI Open" class={s.emptyIcon} />
						<TipOfTheDay />
					</div>
				</Show>

				{/* PaneTree renderer — hidden when an orphan tab overlays */}
				<Show when={paneLayoutStore.isSplit() && paneLayoutStore.getRoot()}>
					{(root) => (
						<div style={{ visibility: hasActiveOrphan() ? "hidden" : "visible", display: "contents" }}>
							<PaneNodeView
								onOpenSettings={props.onOpenSettings}
								node={root()}
								visible={() => !hasActiveOrphan()}
								onCloseTab={props.onCloseTab}
								onOpenFilePath={props.onOpenFilePath}
								onTerminalFocus={props.onTerminalFocus}
								onCwdChange={props.onCwdChange}
								onNewTerminal={props.onNewTerminal}
							/>
						</div>
					)}
				</Show>

				{/* Flat rendering — shown when NOT in split mode, OR for orphan tabs
             (active but not assigned to any pane group) that overlay the split */}
				{(() => {
					const split = () => paneLayoutStore.isSplit();
					const isOrphan = (id: string) => split() && !paneLayoutStore.getGroupForTab(id);
					const shouldShow = (id: string, isActive: boolean) => isActive && (!split() || isOrphan(id));

					return (
						<>
							{/* Terminal panes */}
							<For each={terminalsStore.getIds()}>
								{(id) => {
									const terminal = terminalsStore.get(id);
									const isDetached = () => terminalsStore.isDetached(id);

									const metaHotkeys = createMemo(() => {
										const path = repositoriesStore.getRepoPathForTerminal(id);
										if (!path) return undefined;
										return repoSettingsStore.getEffectiveField(path, "terminalMetaHotkeys");
									});

									return (
										<div
											class="terminal-pane"
											classList={{
												active: shouldShow(id, terminalsStore.state.activeId === id && !isDetached()),
												detached: isDetached(),
											}}
											style={isDetached() ? { display: "none" } : undefined}
											data-drop-target="pane"
										>
											<Terminal
												onOpenSettings={props.onOpenSettings}
												id={id}
												cwd={terminal?.cwd || null}
												onFocus={props.onTerminalFocus}
												onOpenFilePath={props.onOpenFilePath}
												metaHotkeys={metaHotkeys()}
												onCwdChange={props.onCwdChange}
											/>
										</div>
									);
								}}
							</For>

							{/* Diff tabs */}
							<For each={diffTabsStore.getIds()}>
								{(id) => {
									const diffTab = diffTabsStore.get(id);
									return (
										<div
											class="terminal-pane diff-pane"
											classList={{ active: shouldShow(id, diffTabsStore.state.activeId === id) }}
											onContextMenu={(e) => e.stopPropagation()}
										>
											{diffTab && (
												<Suspense>
													<DiffTab
														tabId={id}
														repoPath={diffTab.repoPath}
														filePath={diffTab.filePath}
														scope={diffTab.scope}
														untracked={diffTab.untracked}
														onClose={() => props.onCloseTab(id)}
													/>
												</Suspense>
											)}
										</div>
									);
								}}
							</For>

							{/* Markdown tabs */}
							<For each={mdTabsStore.getIds()}>
								{(id) => {
									const mdTab = mdTabsStore.get(id);
									return (
										<div
											class="terminal-pane md-pane"
											classList={{ active: shouldShow(id, mdTabsStore.state.activeId === id) }}
											onContextMenu={(e) => e.stopPropagation()}
										>
											{mdTab && !uiStore.isDetached(markdownDocumentPanelId(id)) && (
												<MdTabContent
													tab={mdTab}
													onClose={() => props.onCloseTab(id)}
													visible={() => shouldShow(id, mdTabsStore.state.activeId === id)}
												/>
											)}
										</div>
									);
								}}
							</For>

							{/* Editor tabs */}
							<For each={editorTabsStore.getIds()}>
								{(id) => {
									const editTab = editorTabsStore.get(id);
									return (
										<div
											class="terminal-pane edit-pane"
											classList={{ active: shouldShow(id, editorTabsStore.state.activeId === id) }}
											onContextMenu={(e) => e.stopPropagation()}
										>
											{editTab && (
												<CodeEditorTabHost
													id={id}
													repoPath={editTab.repoPath}
													fsRoot={editTab.fsRoot}
													filePath={editTab.filePath}
													initialLine={editTab.initialLine}
													initialCol={editTab.initialCol}
													externalEditable={editTab.externalEditable}
													onClose={() => props.onCloseTab(id)}
												/>
											)}
										</div>
									);
								}}
							</For>
						</>
					);
				})()}

				{/* Suggest follow-up actions overlay — inside #terminal-panes for correct centering.
             Timer lives in the overlay: 30s after becoming visible → auto-dismiss.
             Tab switch unmounts the overlay (cancelling the timer); returning remounts it (restarting the timer).
             This way suggestions persist until the user actually sees them. */}
				<Show when={settingsStore.state.suggestFollowups}>
					<SuggestOverlayContainer />
				</Show>

				{/* Drop overlay for external file drag & drop */}
				<Show when={isDragging()}>
					<div class={s.fileDropOverlay}>
						<div class={s.fileDropContent}>
							<svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
								<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
								<polyline points="14 2 14 8 20 8" />
								<line x1="12" y1="18" x2="12" y2="12" />
								<polyline points="9 15 12 12 15 15" />
							</svg>
							<span>Drop files to open</span>
						</div>
					</div>
				</Show>
			</div>

			{/* Side panels (must be inside #terminal-container for flex row layout) */}
			{props.children}
		</div>
	);
};
