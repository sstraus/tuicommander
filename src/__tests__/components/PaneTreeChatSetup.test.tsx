import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { ViewModeToggle } from "../../components/Terminal/TerminalChatView";

// Keep the real toggle while excluding the native terminal renderer from this boundary test.
vi.mock("../../components/Terminal/Terminal", () => ({
	Terminal: (props: { id: string; onOpenSettings?: (tab?: string) => void }) => (
		<ViewModeToggle terminalId={props.id} onOpenSettings={props.onOpenSettings} />
	),
}));

import { PaneNodeView } from "../../components/PaneTree/PaneTree";
import { paneLayoutStore } from "../../stores/paneLayout";
import { terminalsStore } from "../../stores/terminals";

afterEach(() => {
	cleanup();
	for (const id of terminalsStore.getIds()) terminalsStore.remove(id);
	paneLayoutStore.reset();
	paneLayoutStore._testCancelPendingSave();
});

it("keeps Codex Chat setup reachable through nested split panes", () => {
	// Catches: the split renderer drops the settings callback, hiding Set up Chat.
	const id = terminalsStore.add({
		sessionId: "codex-unbound",
		cwd: "/repo",
		name: "Codex CLI",
		fontSize: 13,
		awaitingInput: null,
		agentType: "codex",
		agentSessionId: null,
	});
	const groupId = paneLayoutStore.createGroup();
	paneLayoutStore.addTab(groupId, { id, type: "terminal" });
	const emptyGroupId = paneLayoutStore.createGroup();
	const root = {
		type: "branch" as const,
		id: "split",
		direction: "vertical" as const,
		ratios: [0.5, 0.5],
		children: [
			{ type: "leaf" as const, id: groupId },
			{ type: "leaf" as const, id: emptyGroupId },
		],
	};
	paneLayoutStore.setRoot(root);
	const openSettings = vi.fn();
	const view = render(() => (
		<PaneNodeView
			node={root}
			onCloseTab={() => {}}
			onOpenFilePath={() => {}}
			onTerminalFocus={() => {}}
			onOpenSettings={openSettings}
		/>
	));
	fireEvent.click(view.getByRole("button", { name: "Set up Chat" }));
	expect(openSettings).toHaveBeenCalledExactlyOnceWith("agents");
});
