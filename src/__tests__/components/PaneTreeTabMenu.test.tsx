import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("../../components/Terminal/Terminal", () => ({ Terminal: () => <div data-testid="terminal-stub" /> }));

import { PaneNodeView } from "../../components/PaneTree/PaneTree";
import { paneLayoutStore } from "../../stores/paneLayout";
import { terminalsStore } from "../../stores/terminals";

afterEach(() => {
	cleanup();
	paneLayoutStore.reset();
	paneLayoutStore._testCancelPendingSave();
});

it("catches a terminal tab menu entry that invokes a Tauri command which does not exist", async () => {
	const id = terminalsStore.add({ sessionId: "s1", cwd: "/r", name: "t", fontSize: 13, awaitingInput: null });
	const groupId = paneLayoutStore.createGroup();
	paneLayoutStore.setRoot({ type: "leaf", id: groupId });
	paneLayoutStore.addTab(groupId, { id, type: "terminal" });
	const other = terminalsStore.add({ sessionId: "s2", cwd: "/r", name: "u", fontSize: 13, awaitingInput: null });
	paneLayoutStore.addTab(groupId, { id: other, type: "terminal" });
	const { container } = render(() => (
		<PaneNodeView
			node={paneLayoutStore.getRoot()!}
			onCloseTab={() => {}}
			onOpenFilePath={() => {}}
			onTerminalFocus={() => {}}
		/>
	));
	fireEvent.contextMenu(container.querySelector(".pane-tab") as Element);
	expect(await screen.findByText("Close Tab")).toBeInTheDocument();
	expect(screen.getByText(/Global Workspace/)).toBeInTheDocument();
	expect(screen.queryByText("Toggle AI Suggestions")).not.toBeInTheDocument();
	terminalsStore.remove(id);
	terminalsStore.remove(other);
});
