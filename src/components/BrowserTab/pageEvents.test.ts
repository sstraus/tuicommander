import { beforeEach, describe, expect, it, vi } from "vitest";

const addBrowser = vi.fn();
const toastAdd = vi.fn();
const reply = vi.fn().mockResolvedValue(undefined);
const openDialog = vi.fn();

vi.mock("../../stores/mdTabs", () => ({ mdTabsStore: { addBrowser } }));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: toastAdd } }));
vi.mock("../../stores/appLogger", () => ({ appLogger: { warn: vi.fn() } }));
vi.mock("../../i18n", () => ({ t: (_key: string, fallback: string) => fallback }));
vi.mock("../../utils/nativeDialog", () => ({ openDialog }));
vi.mock("./browserClient", () => ({ browserFileChooserReply: reply }));

const { handlePageEvent } = await import("./pageEvents");
const ctx = { tabId: "7", repoPath: "/repo" };
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("handlePageEvent", () => {
	beforeEach(() => vi.clearAllMocks());

	// Catches: a popup opening a second backend page instead of attaching the one that exists.
	it("opens a popup as a tab attached to its backend id", () => {
		handlePageEvent({ type: "popup", tabId: "9", url: "https://a.test" }, ctx);
		expect(addBrowser).toHaveBeenCalledWith("https://a.test", "/repo", "9");
	});

	// Catches: a cancelled picker leaving the page's chooser open (no reply).
	it("answers a cancelled file chooser with null paths", async () => {
		openDialog.mockResolvedValue(null);
		handlePageEvent({ type: "file_chooser", id: "f1", multiple: true }, ctx);
		await settle();
		expect(reply).toHaveBeenCalledWith("7", "f1", null);
	});

	// Catches: several files handed to a single-file input.
	it("passes one path for a single-file chooser", async () => {
		openDialog.mockResolvedValue(["/a", "/b"]);
		handlePageEvent({ type: "file_chooser", id: "f2", multiple: false }, ctx);
		await settle();
		expect(reply).toHaveBeenCalledWith("7", "f2", ["/a"]);
	});

	// Catches: no toast when a download finishes, or one for every progress tick.
	it("toasts only completed and canceled downloads", () => {
		const base = { type: "download", id: "g", filename: "r.pdf", received: 1, total: 2 } as const;
		handlePageEvent({ ...base, state: "progress" }, ctx);
		handlePageEvent({ ...base, state: "completed", path: "/d/r.pdf" }, ctx);
		expect(toastAdd).toHaveBeenCalledTimes(1);
		expect(toastAdd.mock.calls[0][1]).toBe("/d/r.pdf");
	});
});
