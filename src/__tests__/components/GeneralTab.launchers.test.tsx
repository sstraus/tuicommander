import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { mockInvoke } = vi.hoisted(() => ({ mockInvoke: vi.fn() }));

vi.mock("../../invoke", () => ({ invoke: mockInvoke, listen: vi.fn().mockResolvedValue(vi.fn()) }));
vi.mock("../../transport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../transport")>()),
	isTauri: () => true,
}));
vi.mock("../../stores/appLogger", () => ({
	appLogger: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
}));

import { GeneralTab } from "../../components/SettingsPanel/tabs/GeneralTab";
import { settingsStore } from "../../stores/settings";

describe("GeneralTab custom launchers", () => {
	beforeEach(() => {
		mockInvoke.mockResolvedValue(undefined);
		settingsStore.setCustomLaunchers([{ id: "l1", name: "Code", executable: "code", args: [], enabled: true }]);
	});
	afterEach(() => {
		cleanup();
		settingsStore.setCustomLaunchers([]);
	});

	// Catches: the launcher array replaced per keystroke, rebuilding the row and dropping input focus (review #93).
	it("keeps the same input element while the launcher name is typed", () => {
		const { container } = render(() => <GeneralTab />);
		const input = container.querySelector<HTMLInputElement>('[data-setting-id="app.custom_launchers.{id}.name"]');
		expect(input).not.toBeNull();
		fireEvent.input(input as HTMLInputElement, { target: { value: "Code Insiders" } });
		expect(settingsStore.state.customLaunchers[0].name).toBe("Code Insiders");
		const after = container.querySelector('[data-setting-id="app.custom_launchers.{id}.name"]');
		expect(after).toBe(input);
	});
});
