import { EditorView } from "@codemirror/view";
import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CodeEditorTab } from "../../components/CodeEditorPanel/CodeEditorTab";
import { editorTabsStore } from "../../stores/editorTabs";
import { repositoriesStore } from "../../stores/repositories";
import { nextAnimationFrame } from "../helpers/animationFrame";

const disk = new Map<string, string>();
const writeFile = vi.hoisted(() => vi.fn());

vi.mock("../../invoke", () => ({
	invoke: vi.fn(async (command: string, args?: { file?: string }) => {
		if (command === "read_editor_file") return disk.get(args?.file ?? "") ?? "";
		if (command === "stat_path") return null;
		if (command === "mdkb_outline" || command === "get_gutter_changes" || command === "get_file_blame") return [];
		return undefined;
	}),
}));
vi.mock("../../hooks/useFileBrowser", () => ({ useFileBrowser: () => ({ writeFile }) }));

const opened: string[] = [];
function mount(file: string) {
	const id = editorTabsStore.add("/repo", file, undefined, { background: true });
	opened.push(id);
	const result = render(() => <CodeEditorTab id={id} repoPath="/repo" filePath={file} />);
	const view = async () => {
		await waitFor(() => expect(result.container.querySelector(".cm-editor")).not.toBeNull());
		return EditorView.findFromDOM(result.container.querySelector<HTMLElement>(".cm-editor")!)!;
	};
	return { id, ...result, view };
}

afterEach(async () => {
	await nextAnimationFrame();
	for (const id of opened.splice(0)) editorTabsStore.remove(id);
	disk.clear();
	writeFile.mockReset();
	document.body.innerHTML = "";
});

describe("CodeEditorTab save", () => {
	// Catches: a failed save hiding the editor (and its unsaved text) for good.
	it("keeps the editor visible after a failed save and clears the notice after a good one", async () => {
		disk.set("f.ts", "base");
		writeFile.mockRejectedValueOnce(new Error("disk full")).mockResolvedValue(undefined);
		const { view, container, getByTitle, findByRole, queryByRole, unmount } = mount("f.ts");
		const editor = await view();
		await waitFor(() => expect(editor.state.doc.toString()).toBe("base"));
		editor.dispatch({ changes: { from: 4, insert: "!" } });
		fireEvent.click(getByTitle(/Save/));
		expect(await findByRole("alert")).toHaveTextContent("disk full");
		const host = container.querySelector<HTMLElement>(".cm-editor")!.closest<HTMLElement>("[style]");
		expect(host?.style.display).not.toBe("none");
		fireEvent.click(getByTitle(/Save/));
		await waitFor(() => expect(queryByRole("alert")).toBeNull());
		unmount();
	});

	// Catches: text typed while the write is in flight being marked saved, so close skips the prompt.
	it("stays dirty when text was typed while the save was in flight", async () => {
		disk.set("g.ts", "base");
		let finish: () => void = () => {};
		writeFile.mockImplementation(() => new Promise<void>((r) => (finish = r)));
		const { id, view, getByTitle, unmount } = mount("g.ts");
		const editor = await view();
		await waitFor(() => expect(editor.state.doc.toString()).toBe("base"));
		editor.dispatch({ changes: { from: 4, insert: "!" } });
		fireEvent.click(getByTitle(/Save/));
		await waitFor(() => expect(writeFile).toHaveBeenCalledWith(expect.anything(), "g.ts", "base!"));
		editor.dispatch({ changes: { from: 5, insert: "?" } });
		finish();
		await waitFor(() => expect(writeFile).toHaveBeenCalledTimes(1));
		await nextAnimationFrame();
		expect(editorTabsStore.get(id)?.isDirty).toBe(true);
		unmount();
	});

	// Catches: an empty file treated as not loaded, so an external write to it is never detected.
	it("picks up an external write to a file that was empty when opened", async () => {
		disk.set("e.ts", "");
		const { view, unmount } = mount("e.ts");
		const editor = await view();
		await nextAnimationFrame();
		disk.set("e.ts", "agent wrote this");
		repositoriesStore.bumpRevision("/repo");
		await waitFor(() => expect(editor.state.doc.toString()).toBe("agent wrote this"));
		unmount();
	});
});
