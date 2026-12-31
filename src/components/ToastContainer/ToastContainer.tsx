import { batch, type Component } from "solid-js";
import { appLogger } from "../../stores/appLogger";
import { globalWorkspaceStore } from "../../stores/globalWorkspace";
import { paneLayoutStore } from "../../stores/paneLayout";
import { repositoriesStore } from "../../stores/repositories";
import { paneLayoutKey, savedPaneLayouts } from "../../stores/savedPaneLayouts";
import { activatePaneExclusively } from "../../stores/tabManager";
import { terminalsStore } from "../../stores/terminals";
import { type Toast, toastsStore } from "../../stores/toasts";
import { uiStore } from "../../stores/ui";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { pathBasename } from "../../utils/pathUtils";
import { type RepoAction, ToastList } from "./ToastList";

/** Closing the toast never navigates; the explicit action owns navigation. */
function dismiss(toast: Toast): void {
	toastsStore.remove(toast.id);
}

/** The repo a toast came from, for the badge. Prefers what the backend resolved
 *  from the caller's cwd; falls back to the repo owning the speaking terminal, so
 *  a toast still names its repo when the cwd matched none. */
function toastRepoName(toast: Toast): string | null {
	const fromOrigin = toast.repoPath;
	if (fromOrigin) return pathBasename(fromOrigin);
	if (!toast.sessionId) return null;
	const terminalId = terminalsStore.findBySessionId(toast.sessionId);
	const repoPath = terminalId ? repositoriesStore.getRepoPathForTerminal(terminalId) : null;
	return repoPath ? pathBasename(repoPath) : null;
}

function toastOriginTerminal(toast: Toast): string | undefined {
	const id = toast.sessionId ? terminalsStore.findBySessionId(toast.sessionId) : undefined;
	return id && !terminalsStore.isDetached(id) ? id : undefined;
}

function canNavigateToRepo(repoPath: string | undefined): repoPath is string {
	return !!repoPath && repoPath !== repositoriesStore.state.activeRepoPath && !!repositoriesStore.get(repoPath);
}

const repoActions = new WeakMap<Toast, RepoAction>();

function toastRepoAction(toast: Toast): RepoAction | null {
	const repoPath = toast.repoPath;
	const terminalId = toastOriginTerminal(toast);
	if (terminalId) {
		if (terminalId === terminalsStore.state.activeId) return null;
	} else if (!canNavigateToRepo(repoPath)) {
		return null;
	}

	let action = repoActions.get(toast);
	if (!action) {
		action = {
			get label() {
				return toastOriginTerminal(toast) ? "Go to terminal" : "Go to repo";
			},
			onClick: () => {
				const terminalId = toastOriginTerminal(toast);
				if (terminalId) {
					navigateToTerminal(terminalId);
					return true;
				}
				// Re-check the fallback at activation time: origins can close and repos
				// can disappear while a toast is visible. Refusal keeps the toast visible.
				if (!canNavigateToRepo(repoPath)) {
					appLogger.warn("app", "Toast navigation: no available destination", { repoPath, sessionId: toast.sessionId });
					return false;
				}
				// A repo-only switch must not leave a foreign terminal (and its Chat
				// composer) active. Reuse terminal navigation for a surviving tab.
				const repo = repositoriesStore.get(repoPath)!;
				const workspace = repo.activeWorkspaceId ? repo.workspaces[repo.activeWorkspaceId] : undefined;
				const liveIds = (workspace?.terminals ?? []).filter(
					(id) => terminalsStore.get(id) && !terminalsStore.isDetached(id),
				);
				const remembered = workspace?.lastActiveTerminal;
				const target = remembered && liveIds.includes(remembered) ? remembered : liveIds[0];
				if (target) {
					navigateToTerminal(target);
				} else {
					batch(() => {
						globalWorkspaceStore.deactivate();
						const previous = repositoriesStore.getActive();
						if (paneLayoutStore.isSplit() && previous?.activeWorkspaceId) {
							savedPaneLayouts.set(
								paneLayoutKey(previous.path, previous.activeWorkspaceId),
								paneLayoutStore.serialize(),
							);
						}
						repositoriesStore.setActive(repoPath);
						paneLayoutStore.reset();
						activatePaneExclusively("terminals");
						terminalsStore.setActive(null);
					});
				}
				return true;
			},
		};
		repoActions.set(toast, action);
	}

	return action;
}

export const ToastContainer: Component = () => {
	return (
		<ToastList
			onDismiss={dismiss}
			repoName={toastRepoName}
			repoAction={toastRepoAction}
			rightInset={uiStore.state.aiChatPanelMeasuredWidth}
		/>
	);
};
