import { cleanup, render } from "@solidjs/testing-library";
import { ErrorBoundary } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.unmock("../../stores/appLogger");

import { CodeEditorTabHost } from "../../components/CodeEditorPanel/CodeEditorTabHost";

// WebKit's dynamic import rejects with this message when Vite returns 504.
vi.mock("../../components/CodeEditorPanel/CodeEditorTab", () => {
	throw new TypeError("Importing a module script failed.");
});

afterEach(() => {
	cleanup();
	vi.restoreAllMocks();
});

it("a rejected editor import leaves the surrounding terminal workspace available", async () => {
	const errorLog = vi.spyOn(console, "error").mockImplementation(() => {});
	const { findByRole, getByText, queryByText } = render(() => (
		<ErrorBoundary fallback={<h2>TUICommander crashed</h2>}>
			<div>Terminal workspace</div>
			<CodeEditorTabHost id="editor-1" repoPath="/repo" filePath="src/a.ts" onClose={() => {}} />
		</ErrorBoundary>
	));

	expect((await findByRole("alert")).textContent).toContain("Could not load the editor");
	expect(getByText("Terminal workspace")).toBeTruthy();
	expect(queryByText("TUICommander crashed")).toBeNull();
	expect(errorLog.mock.calls).toEqual([["[editor]", "Editor tab failed"]]);
});
