import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ windows: false }));
vi.mock("../../platform", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../platform")>()),
	isWindows: () => mocks.windows,
}));

import { quoteDroppedPath } from "../../hooks/useFileDrop";

describe("quoteDroppedPath", () => {
	beforeEach(() => {
		mocks.windows = false;
	});

	// Catches: backslash-escaping a Windows path into `C\:\\Users\\me\\a\ b.txt`.
	it("double-quotes a Windows path for cmd and PowerShell without escaping separators", () => {
		expect(quoteDroppedPath("C:\\Users\\me\\a b.txt", "windows-native")).toBe('"C:\\Users\\me\\a b.txt"');
	});

	it("falls back to the platform when the shell family is unknown", () => {
		mocks.windows = true;
		expect(quoteDroppedPath("C:\\a b.txt", "unknown")).toBe('"C:\\a b.txt"');
		mocks.windows = false;
		expect(quoteDroppedPath("/workspace/a b.txt", "unknown")).toBe("/workspace/a\\ b.txt");
	});

	it("keeps backslash escaping for POSIX shells, including git-bash on Windows", () => {
		mocks.windows = true;
		expect(quoteDroppedPath("/workspace/a b(1).txt", "posix")).toBe("/workspace/a\\ b\\(1\\).txt");
		expect(quoteDroppedPath("C:\\Users\\a.txt", "posix")).toBe("C\\:\\\\Users\\\\a.txt");
	});
});
