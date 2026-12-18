/** Sidebar positions 1 and 2 are reserved for the Orchestrator and Architect. */
export const FIRST_BRANCH_SHORTCUT = 3;

/** Which badge set the Cmd+Ctrl hold reveals: tabs in the global workspace, sidebar branches otherwise. */
export function quickSwitcherHints(visible: boolean, globalWorkspaceActive: boolean) {
	return {
		sidebar: visible && !globalWorkspaceActive,
		tabBar: visible && globalWorkspaceActive,
	};
}
