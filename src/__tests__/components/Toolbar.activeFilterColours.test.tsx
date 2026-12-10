import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../components/IdeLauncher", () => ({ IdeLauncher: () => <div /> }));
vi.mock("@tauri-apps/api/event", () => ({
	listen: vi.fn().mockResolvedValue(vi.fn()),
	emit: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@tauri-apps/api/window", () => ({
	getCurrentWindow: vi.fn(() => ({ listen: vi.fn().mockResolvedValue(vi.fn()), setTitle: vi.fn() })),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn().mockResolvedValue(null) }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn().mockResolvedValue(undefined) }));

import { Toolbar } from "../../components/Toolbar/Toolbar";
import { uiStore } from "../../stores/ui";

afterEach(() => {
	cleanup();
	uiStore._testCancelPendingSave();
});

// Catches shared ghost styles overriding the active filter after the Button migration,
// and the default (rich) density mode rendering identically to compact and harness.
describe("Toolbar active filter colors", () => {
	it.each([false, true])(
		"keeps active filter accent regardless of stylesheet order (shared last: %s)",
		(sharedLast) => {
			const paths = ["src/components/ui/FormControls.module.css", "src/components/Toolbar/Toolbar.module.css"];
			if (sharedLast) paths.reverse();
			const sheet = document.createElement("style");
			sheet.textContent =
				":root { --accent: #007acc; --text-on-accent: #ffffff; --fg-secondary: #a0a0a0; }\n" +
				paths.map((path) => readFileSync(resolve(process.cwd(), path), "utf8")).join("\n");
			document.head.append(sheet);
			uiStore.setSidebarVisible(true);
			uiStore.setRepoFilterActiveOnly(true);
			try {
				const { container } = render(() => <Toolbar />);
				const filter = container.querySelector(
					"button[title='Showing active repos only — click to show all']",
				) as HTMLButtonElement;
				expect(filter).not.toBeNull();
				expect(getComputedStyle(filter).backgroundColor).toBe("#007acc");
				expect(getComputedStyle(filter).color).toBe("#ffffff");
				const density = container.querySelector("[data-testid='sidebar-density-toggle']") as HTMLButtonElement;
				for (let i = 0; i < 3; i++) {
					expect(getComputedStyle(density).backgroundColor).toBe(
						uiStore.state.sidebarDensityMode === "rich" ? "transparent" : "#007acc",
					);
					fireEvent.click(density);
				}
				fireEvent.click(filter);
				expect(uiStore.state.repoFilterActiveOnly).toBe(false);
				expect(getComputedStyle(filter).backgroundColor).toBe("transparent");
				expect(getComputedStyle(filter).color).toBe("#a0a0a0");
				fireEvent.click(filter);
				expect(getComputedStyle(filter).backgroundColor).toBe("#007acc");
			} finally {
				uiStore.setRepoFilterActiveOnly(false);
				sheet.remove();
			}
		},
	);
});
