import { fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActionEntry } from "../../actions/actionRegistry";
import { CommandPalette } from "../../components/CommandPalette/CommandPalette";
import { commandPaletteStore } from "../../stores/commandPalette";
import { mdTabsStore } from "../../stores/mdTabs";

const zoom: ActionEntry = { id: "zoom-in", label: "Zoom In", category: "View", keybinding: "", execute: vi.fn() };

function typeQuery(container: HTMLElement, value: string) {
	const input = container.querySelector<HTMLInputElement>('[aria-label="Command palette search"]');
	fireEvent.input(input as HTMLInputElement, { target: { value } });
}

describe("CommandPalette typed address", () => {
	let addBrowser: ReturnType<typeof vi.spyOn>;
	beforeEach(() => {
		commandPaletteStore.close();
		addBrowser = vi.spyOn(mdTabsStore, "addBrowser").mockReturnValue("md-1");
	});
	afterEach(() => {
		commandPaletteStore.close();
		vi.restoreAllMocks();
	});

	// Catches: a domain typed without a scheme not offering the Browser tab, or Enter running another command.
	it("opens a domain typed without a scheme in a Browser tab on Enter", () => {
		const { container } = render(() => <CommandPalette actions={[zoom]} />);
		commandPaletteStore.open();
		typeQuery(container, "google.com");
		expect(container.textContent).toContain("Open https://google.com in a Browser tab");
		fireEvent.keyDown(document, { key: "Enter" });
		expect(addBrowser).toHaveBeenCalledTimes(1);
		expect(addBrowser.mock.calls[0][0]).toBe("https://google.com");
		expect(zoom.execute).not.toHaveBeenCalled();
		expect(commandPaletteStore.state.isOpen).toBe(false);
		expect(commandPaletteStore.state.recentActions.some((id) => id.startsWith("open-address:"))).toBe(false);
	});

	// Catches: a plain command query getting a Browser entry ahead of the command.
	it("offers no Browser entry for a command query", () => {
		const { container } = render(() => <CommandPalette actions={[zoom]} />);
		commandPaletteStore.open();
		typeQuery(container, "zoom in");
		expect(container.textContent).not.toContain("Browser tab");
	});

	// Catches: a browser or phone client offering a Browser tab it cannot run.
	it("offers no Browser entry in browser mode", () => {
		const { container } = render(() => <CommandPalette actions={[]} browserMode />);
		commandPaletteStore.open();
		typeQuery(container, "https://example.com");
		expect(container.textContent).not.toContain("Browser tab");
	});
});
