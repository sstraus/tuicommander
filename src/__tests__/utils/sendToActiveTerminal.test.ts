import { beforeEach, describe, expect, it, vi } from "vitest";

const { mockSendCommand, mockGetActive, mockToastAdd } = vi.hoisted(() => ({
	mockSendCommand: vi.fn(),
	mockGetActive: vi.fn(),
	mockToastAdd: vi.fn(),
}));

vi.mock("../../invoke", () => ({ invoke: vi.fn() }));
vi.mock("../../utils/sendCommand", () => ({
	sendCommand: mockSendCommand,
	getShellFamily: vi.fn().mockResolvedValue("posix"),
}));
vi.mock("../../stores/terminals", () => ({
	terminalsStore: { getActive: mockGetActive, getAgentTypeForSession: vi.fn() },
}));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: mockToastAdd } }));

import { sendTextToActiveTerminal } from "../../utils/sendToActiveTerminal";

describe("sendTextToActiveTerminal", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		vi.stubGlobal("requestAnimationFrame", (cb: () => void) => cb());
	});

	// Catches: callers marking an idea as used when nothing was sent (review #87).
	it("resolves false and tells the user when there is no active session", async () => {
		mockGetActive.mockReturnValue(undefined);
		expect(await sendTextToActiveTerminal("hello")).toBe(false);
		expect(mockSendCommand).not.toHaveBeenCalled();
		expect(mockToastAdd).toHaveBeenCalled();
	});

	it("resolves false and tells the user when the write fails", async () => {
		mockGetActive.mockReturnValue({ sessionId: "s1", ref: undefined });
		mockSendCommand.mockRejectedValueOnce(new Error("write_pty failed"));
		expect(await sendTextToActiveTerminal("hello")).toBe(false);
		expect(mockToastAdd).toHaveBeenCalled();
	});

	it("resolves true when the text was written", async () => {
		mockGetActive.mockReturnValue({ sessionId: "s1", ref: undefined });
		mockSendCommand.mockResolvedValueOnce(undefined);
		expect(await sendTextToActiveTerminal("hello")).toBe(true);
		expect(mockToastAdd).not.toHaveBeenCalled();
	});
});
