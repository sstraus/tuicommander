import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { expect, test } from "vitest";
import { markdownProviderRegistry } from "../../../plugins/markdownProviderRegistry";
import { uiStore } from "../../../stores/ui";
import { MarkdownTab } from "../MarkdownTab";

test("Light toggles the rendered document, persists globally and is used by new tabs", async () => {
	uiStore.setMarkdownLight(false);
	const provider = markdownProviderRegistry.register("appearance", {
		provideContent: async () => "# A readable document\n\n[Link](https://example.com)",
	});
	try {
		const first = render(() => (
			<MarkdownTab tab={{ id: "appearance-one", type: "virtual", title: "First", contentUri: "appearance:one" }} />
		));
		await waitFor(() => expect(first.getByText("A readable document")).toBeVisible());
		const toggle = first.getByRole("button", { name: "Light" });
		expect(toggle).toHaveAttribute("aria-pressed", "false");
		fireEvent.click(toggle);
		expect(toggle).toHaveAttribute("aria-pressed", "true");
		expect(first.container.querySelector(".lightView #markdown-content")).not.toBeNull();
		expect(localStorage.getItem("tui-commander-markdown-light")).toBe("true");
		first.unmount();
		const second = render(() => (
			<MarkdownTab tab={{ id: "appearance-two", type: "virtual", title: "Second", contentUri: "appearance:two" }} />
		));
		await waitFor(() => expect(second.getByText("A readable document")).toBeVisible());
		expect(second.getByRole("button", { name: "Light" })).toHaveAttribute("aria-pressed", "true");
		expect(second.container.querySelector(".lightView #markdown-content")).not.toBeNull();
		fireEvent.click(second.getByRole("button", { name: "Light" }));
		expect(second.container.querySelector(".lightView")).toBeNull();
		expect(localStorage.getItem("tui-commander-markdown-light")).toBe("false");
	} finally {
		cleanup();
		provider.dispose();
		uiStore.setMarkdownLight(false);
	}
});
