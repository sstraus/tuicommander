// @vitest-environment jsdom
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { SetupChecklist } from "../../components/AIChatPanel/SetupChecklist";
import { egoCli } from "../../services/egoCli";

vi.mock("../../services/egoCli", () => ({ egoCli: { providers: vi.fn() } }));
vi.mock("../../services/settingsRefresh", () => ({ settingsRefresh: { register: () => () => {} } }));
vi.mock("../../stores/acpTranscript", () => ({ acpTranscript: { hasSuccessfulReply: () => false } }));

afterEach(cleanup);

// Catches: whitespace enables setup, provider failure clears the executable row, or phones point at unavailable local settings.
it("reports only the selected executable as configured, independently of detection and provider queries", async () => {
	vi.mocked(egoCli.providers).mockRejectedValue(new Error("Provider query unavailable"));
	for (const executable of ["", " \t ", "/selected/bin/ego"]) {
		vi.mocked(egoCli.providers).mockClear();
		const props = { active: true, executable, configureEgo: () => {} };
		const view = render(() => <SetupChecklist {...props} />);
		const rows = await view.findAllByRole("listitem");
		if (executable === "/selected/bin/ego") {
			await vi.waitFor(() => expect(egoCli.providers).toHaveBeenCalledOnce());
			// Drain the rejected query: provider availability must not redefine executable configuration.
			await Promise.resolve();
			expect.soft(rows[0].textContent).toBe("ego executable ✓Configured at /selected/bin/ego");
		} else {
			expect
				.soft(rows[0].textContent)
				.toBe("ego executableNot configured. Configure ego on the host in General SettingsConfigure ego");
			expect.soft(rows[1].textContent).toBe("Provider and modelConfigure ego first");
			expect.soft(rows[2].textContent).toBe("Sign-inConfigure ego first");
			expect.soft(egoCli.providers).not.toHaveBeenCalled();
		}
		view.unmount();
	}
	const phone = render(() => <SetupChecklist active executable="" />);
	expect(phone.getAllByRole("listitem")[0].textContent).toBe("ego executableNot configured. Configure ego on the host");
	expect(phone.queryByRole("button", { name: "Configure ego" })).toBeNull();
});
