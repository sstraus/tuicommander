// @vitest-environment jsdom
import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";

afterEach(cleanup);

// Catches: a command of the session that opens as a file, and a real path that stops being a link.
it.each([
	["/compact", []],
	["/compact keep /Users/x/file.md", ["/Users/x/file.md"]],
	["/Users/x/file.md", ["/Users/x/file.md"]],
	["Read /compact and /Users/x/file.md", ["/compact", "/Users/x/file.md"]],
	["/unknown", ["/unknown"]],
])("links the paths of the user message %s", (text, links) => {
	render(() => (
		<Transcript
			entries={() => [{ id: "e1", kind: "user", text }]}
			commands={() => [{ name: "compact" }]}
			busy={() => false}
			emptyMessage=""
		/>
	));
	expect(screen.queryAllByRole("link").map((link) => link.textContent)).toEqual(links);
	expect(document.body.textContent).toContain(text);
});
