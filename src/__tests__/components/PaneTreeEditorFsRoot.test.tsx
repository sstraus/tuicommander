import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { PaneNodeView } from "../../components/PaneTree/PaneTree";
import { editorTabsStore } from "../../stores/editorTabs";
import { paneLayoutStore } from "../../stores/paneLayout";

const editorProps = vi.hoisted(() => ({ last: null as null | Record<string, unknown> }));

vi.mock("../../components/CodeEditorPanel/CodeEditorTab", () => ({
	CodeEditorTab: (props: Record<string, unknown>) => {
		editorProps.last = props;
		return <div data-testid="editor-stub" />;
	},
}));

afterEach(() => {
	cleanup();
	editorTabsStore.clearAll();
	paneLayoutStore.reset();
	paneLayoutStore._testCancelPendingSave();
	editorProps.last = null;
});

it("split-pane editor reads and saves under the tab's worktree fsRoot, not the main checkout", async () => {
	const id = editorTabsStore.add("/repo", "src/a.ts", undefined, { fsRoot: "/repo-wt/feature" });
	const groupId = paneLayoutStore.createGroup();
	paneLayoutStore.setRoot({ type: "leaf", id: groupId });
	paneLayoutStore.addTab(groupId, { id, type: "editor" });

	const { findByTestId } = render(() => (
		<PaneNodeView
			node={paneLayoutStore.getRoot()!}
			onCloseTab={() => {}}
			onOpenFilePath={() => {}}
			onTerminalFocus={() => {}}
		/>
	));
	await findByTestId("editor-stub");
	await waitFor(() => expect(editorProps.last).not.toBeNull());
	expect(editorProps.last?.repoPath).toBe("/repo");
	expect(editorProps.last?.fsRoot).toBe("/repo-wt/feature");
});
