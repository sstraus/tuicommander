import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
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

function respond(failing: Record<string, string>, cli: { installed: boolean }) {
	mockInvoke.mockImplementation(async (cmd: string) => {
		if (failing[cmd]) throw failing[cmd];
		if (cmd === "get_cli_status")
			return { installed: cli.installed, path: "/usr/local/bin/tuic", version_match: true, auto_updatable: false };
		if (cmd === "mdkb_status") return { available: false };
		return undefined;
	});
}

describe("GeneralTab local tools — failed install or uninstall", () => {
	beforeEach(() => mockInvoke.mockReset());
	afterEach(cleanup);

	// Catches: a refused CLI install is only logged, so the button snaps back with no explanation (review #97).
	it("shows why the CLI install failed", async () => {
		respond({ install_cli: "Permission denied: /usr/local/bin" }, { installed: false });
		const { findByText, container } = render(() => <GeneralTab />);
		fireEvent.click(await findByText("Install TUIC CLI"));
		await waitFor(() => expect(container.textContent).toContain("Permission denied: /usr/local/bin"));
	});

	// Catches: a refused CLI uninstall is only logged, so the CLI still shows as installed with no reason (review #97).
	it("shows why the CLI uninstall failed", async () => {
		respond({ uninstall_cli: "Operation not permitted" }, { installed: true });
		const { findByText, container } = render(() => <GeneralTab />);
		fireEvent.click(await findByText("Uninstall"));
		await waitFor(() => expect(container.textContent).toContain("Operation not permitted"));
	});

	// Catches: a failed Code Intelligence install is only logged (the uninstall path already shows it).
	it("shows why the Code Intelligence install failed", async () => {
		respond({ install_mdkb: "Download failed: offline" }, { installed: false });
		const { findByText, container } = render(() => <GeneralTab />);
		fireEvent.click(await findByText("Install MDKB"));
		await waitFor(() => expect(container.textContent).toContain("Download failed: offline"));
	});
});
