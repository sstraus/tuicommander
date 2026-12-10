import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appLogger } from "../../stores/appLogger";
import { type BrowserTab as BrowserTabData, mdTabsStore } from "../../stores/mdTabs";
import { paneLayoutStore } from "../../stores/paneLayout";
import { terminalsStore } from "../../stores/terminals";
import { writeClipboard } from "../../utils/clipboard";
import { ContextMenu, createContextMenu } from "../ContextMenu";
import { TerminalArea } from "../TerminalArea";
import { BrowserTab, RESIZE_DEBOUNCE_MS } from "./BrowserTab";
import type { BrowserEvent } from "./browserClient";
import * as client from "./browserClient";

vi.mock("./browserClient", async (orig) => ({
	...(await orig<typeof import("./browserClient")>()),
	browserOpen: vi.fn(),
	browserClose: vi.fn().mockResolvedValue(undefined),
	browserResize: vi.fn().mockResolvedValue(undefined),
	browserInput: vi.fn().mockResolvedValue(undefined),
	browserDrawn: vi.fn().mockResolvedValue(undefined),
	browserNavigate: vi.fn().mockResolvedValue(undefined),
	browserDesign: vi.fn().mockResolvedValue({ armed: false, cards: [] }),
	browserDesignAgents: vi.fn().mockResolvedValue({ agents: [] }),
	browserChromeDownload: vi.fn().mockResolvedValue(undefined),
	subscribeFrames: vi.fn(),
	subscribeEvents: vi.fn(),
}));

// Keep the real split layout and menu routing without starting a PTY.
vi.mock("../Terminal", () => ({ Terminal: () => <div aria-label="Terminal surface" /> }));

// The OS clipboard is a platform boundary, not part of the backend client.
vi.mock("../../utils/clipboard", () => ({
	readClipboard: vi.fn().mockResolvedValue("from clipboard"),
	writeClipboard: vi.fn().mockResolvedValue(undefined),
}));

const tab: BrowserTabData = {
	type: "browser",
	id: "md-1",
	title: "Browser",
	url: "http://localhost:5173",
	pinned: true,
};
let emit: (e: BrowserEvent) => void;
let observed: ResizeObserverCallback[];
const stopFrames = vi.fn();

beforeEach(() => {
	observed = [];
	vi.stubGlobal(
		"ResizeObserver",
		class {
			constructor(cb: ResizeObserverCallback) {
				observed.push(cb);
			}
			observe() {}
			disconnect() {}
		},
	);
	vi.mocked(client.browserOpen).mockResolvedValue({ tabId: "b1" });
	vi.mocked(client.subscribeFrames).mockReturnValue(stopFrames);
	vi.mocked(client.subscribeEvents).mockImplementation((_id, cb) => {
		emit = cb;
		return () => {};
	});
});
afterEach(() => {
	vi.unstubAllGlobals();
	vi.clearAllMocks();
});

const resizeTo = (width: number, height: number) =>
	observed.forEach((cb) => cb([{ contentRect: { width, height } } as ResizeObserverEntry], {} as ResizeObserver));
const opened = () => waitFor(() => expect(client.subscribeEvents).toHaveBeenCalled());

describe("BrowserTab", () => {
	it("shows install guidance, not a blank canvas, when no browser is installed", async () => {
		vi.mocked(client.browserOpen).mockResolvedValue({ error: { code: "browser_not_installed", message: "none" } });
		render(() => <BrowserTab tab={tab} />);
		expect(await screen.findByText("A Chromium browser is needed")).toBeTruthy();
		expect(screen.getByText("Check again")).toBeTruthy();
		expect(screen.getByText("Open download page")).toBeTruthy();
		expect(client.subscribeFrames).not.toHaveBeenCalled();
	});

	// Catches: the download button doing nothing visible, or a finished download not retrying the open.
	it("downloads Chrome for Testing on consent, shows progress, then opens the tab", async () => {
		vi.mocked(client.browserOpen).mockResolvedValueOnce({ error: { code: "browser_not_installed", message: "none" } });
		render(() => <BrowserTab tab={tab} />);
		fireEvent.click(await screen.findByText("Download Chrome for Testing"));
		expect(client.browserChromeDownload).toHaveBeenCalledTimes(1);
		expect(client.subscribeEvents).toHaveBeenCalledWith(client.CHROME_DOWNLOAD_STREAM, expect.any(Function));
		emit({ type: "chrome_download", state: "downloading", received: 50, total: 200 });
		expect(await screen.findByText("Downloading… 25%")).toBeTruthy();
		emit({ type: "chrome_download", state: "completed", received: 0, total: 0 });
		await waitFor(() => expect(client.browserOpen).toHaveBeenCalledTimes(2));
		await waitFor(() => expect(client.subscribeFrames).toHaveBeenCalled());
	});

	// Catches: a failed or unsupported download leaving the user with a silent dead button.
	it("shows why the download failed and allows another attempt", async () => {
		vi.mocked(client.browserOpen).mockResolvedValue({ error: { code: "browser_not_installed", message: "none" } });
		vi.mocked(client.browserChromeDownload).mockRejectedValueOnce(
			"Chrome for Testing has no build for linux on aarch64.",
		);
		render(() => <BrowserTab tab={tab} />);
		fireEvent.click(await screen.findByText("Download Chrome for Testing"));
		expect(await screen.findByText(/no build for linux on aarch64/)).toBeTruthy();
		expect((screen.getByText("Download Chrome for Testing") as HTMLButtonElement).disabled).toBe(false);
	});

	it("keeps the screencast running only while the tab is visible", async () => {
		const [visible, setVisible] = createSignal(true);
		render(() => <BrowserTab tab={tab} visible={visible} />);
		await waitFor(() => expect(client.subscribeFrames).toHaveBeenCalledTimes(1));
		setVisible(false);
		await waitFor(() => expect(stopFrames).toHaveBeenCalledTimes(1));
		setVisible(true);
		await waitFor(() => expect(client.subscribeFrames).toHaveBeenCalledTimes(2));
	});

	it("debounces resize so a drag sends one viewport with the device pixel ratio", async () => {
		vi.stubGlobal("devicePixelRatio", 2);
		render(() => <BrowserTab tab={tab} />);
		await opened();
		vi.useFakeTimers();
		try {
			for (const w of [800, 810, 820, 830, 840]) resizeTo(w, 600);
			await vi.advanceTimersByTimeAsync(RESIZE_DEBOUNCE_MS - 1);
			expect(client.browserResize).not.toHaveBeenCalled();
			await vi.advanceTimersByTimeAsync(1);
			expect(client.browserResize).toHaveBeenCalledTimes(1);
			expect(client.browserResize).toHaveBeenCalledWith("b1", 840, 600, 2);
		} finally {
			vi.useRealTimers();
		}
	});

	// Catches: a layout resize clearing the last frame when no replacement has arrived.
	it("keeps the canvas bitmap while the viewport resizes", async () => {
		const { container } = render(() => <BrowserTab tab={tab} />);
		await opened();
		const canvas = container.querySelector("canvas")!;
		// Stand in for the backing dimensions of an already painted frame.
		canvas.width = 800;
		canvas.height = 600;
		// Even assigning the same dimensions clears the bitmap in a real canvas.
		const width = vi.spyOn(canvas, "width", "set");
		const height = vi.spyOn(canvas, "height", "set");
		vi.useFakeTimers();
		try {
			resizeTo(500, 600);
			await vi.advanceTimersByTimeAsync(RESIZE_DEBOUNCE_MS);
			expect(client.browserResize).toHaveBeenCalledWith("b1", 500, 600, window.devicePixelRatio || 1);
			expect(width).not.toHaveBeenCalled();
			expect(height).not.toHaveBeenCalled();
		} finally {
			width.mockRestore();
			height.mockRestore();
			vi.useRealTimers();
		}
	});

	it("sends the option value, not its label, when a list entry is picked", async () => {
		render(() => <BrowserTab tab={tab} />);
		await opened();
		emit({
			type: "select_open",
			id: "s1",
			x: 10,
			y: 20,
			width: 200,
			options: [
				{ value: "en", label: "English", selected: true },
				{ value: "it", label: "Italiano" },
			],
		});
		fireEvent.click(await screen.findByText("Italiano"));
		expect(client.browserInput).toHaveBeenCalledWith("b1", { type: "select_pick", id: "s1", value: "it" });
	});

	it("does not stack the browser and terminal menus when switching targets in a split", async () => {
		const browserId = mdTabsStore.addBrowser(tab.url);
		const terminalId = terminalsStore.add({
			sessionId: "s1",
			cwd: "/r",
			name: "shell",
			fontSize: 13,
			awaitingInput: null,
		});
		const browserGroup = paneLayoutStore.createGroup();
		const terminalGroup = paneLayoutStore.createGroup();
		paneLayoutStore.addTab(browserGroup, { id: browserId, type: "markdown" });
		paneLayoutStore.addTab(terminalGroup, { id: terminalId, type: "terminal" });
		paneLayoutStore.setRoot({
			type: "branch",
			direction: "horizontal",
			children: [
				{ type: "leaf", id: terminalGroup },
				{ type: "leaf", id: browserGroup },
			],
			ratios: [0.5, 0.5],
		});
		paneLayoutStore._testCancelPendingSave();
		try {
			const { container } = render(() => {
				const terminalMenu = createContextMenu();
				return (
					<>
						<TerminalArea
							onTerminalFocus={() => {}}
							onCloseTab={() => {}}
							onOpenFilePath={() => {}}
							onContextMenu={terminalMenu.open}
						/>
						<ContextMenu
							items={[{ label: "Close Terminal", action: () => {} }]}
							x={terminalMenu.position().x}
							y={terminalMenu.position().y}
							visible={terminalMenu.visible()}
							closeOnOutsideContextMenu
							onClose={terminalMenu.close}
						/>
					</>
				);
			});
			const pane = (id: string) => within(container.querySelector<HTMLElement>(`[data-group-id="${id}"]`)!);
			const canvas = await pane(browserGroup).findByLabelText("Web page");
			const terminal = pane(terminalGroup).getByLabelText("Terminal surface");
			await opened();
			fireEvent.mouseDown(canvas, { button: 2 });
			fireEvent.contextMenu(canvas, { button: 2, clientX: 30, clientY: 40 });
			expect(screen.getByText("Copy page URL")).toBeInTheDocument();
			expect(screen.queryByText("Close Terminal")).not.toBeInTheDocument();

			// A context-menu request can arrive without a preceding mouse-down.
			fireEvent.contextMenu(terminal);
			expect(screen.getByText("Close Terminal")).toBeInTheDocument();
			expect(screen.queryByText("Copy page URL")).not.toBeInTheDocument();
			fireEvent.contextMenu(pane(browserGroup).getByLabelText("Keyboard input"));
			expect(screen.queryByText("Close Terminal")).not.toBeInTheDocument();
			fireEvent.click(screen.getByText("Copy page URL"));
			expect(writeClipboard).toHaveBeenCalledWith(tab.url);
		} finally {
			cleanup();
			mdTabsStore.remove(browserId);
			terminalsStore.remove(terminalId);
			paneLayoutStore.reset();
			paneLayoutStore._testCancelPendingSave();
		}
	});

	it("sends the OS clipboard text when Paste is chosen from the context menu", async () => {
		const { container } = render(() => <BrowserTab tab={tab} />);
		await opened();
		fireEvent.contextMenu(container.querySelector("canvas") as HTMLCanvasElement, { clientX: 30, clientY: 40 });
		fireEvent.click(await screen.findByText("Paste"));
		await waitFor(() =>
			expect(client.browserInput).toHaveBeenCalledWith("b1", { type: "paste", text: "from clipboard" }),
		);
	});

	it("answers a page dialog with the typed prompt text", async () => {
		render(() => <BrowserTab tab={tab} />);
		await opened();
		emit({ type: "dialog", id: "d1", kind: "prompt", origin: "localhost:5173", message: "Name?", defaultPrompt: "x" });
		const input = (await screen.findByLabelText("Name?")) as HTMLInputElement;
		fireEvent.input(input, { target: { value: "Ada" } });
		fireEvent.click(screen.getByText("OK"));
		expect(client.browserInput).toHaveBeenCalledWith("b1", {
			type: "dialog_reply",
			id: "d1",
			accept: true,
			text: "Ada",
		});
	});

	it("navigates to the typed address and shows the agent action pill", async () => {
		render(() => <BrowserTab tab={tab} />);
		await opened();
		const address = screen.getByLabelText("Address");
		fireEvent.input(address, { target: { value: "example.com/a" } });
		fireEvent.keyDown(address, { key: "Enter" });
		expect(client.browserNavigate).toHaveBeenCalledWith("b1", { url: "https://example.com/a" });
		emit({
			type: "agent_action",
			phase: "start",
			label: "Claude is clicking “Save”",
			target: { x: 1, y: 2, width: 30, height: 10 },
		});
		expect(await screen.findByText("Claude is clicking “Save”")).toBeTruthy();
		expect(screen.getByTestId("agent-target")).toBeTruthy();
		emit({ type: "agent_action", phase: "end", label: "" });
		await waitFor(() => expect(screen.queryByText("Claude is clicking “Save”")).toBeNull());
	});

	// Catches: a tab attached to a page that closed before it mounted looking alive
	// while every click and navigation fails silently (2026-11-30).
	it("shows the closed state when the attached backend page no longer exists", async () => {
		vi.mocked(client.browserDesign).mockRejectedValueOnce("browser tab 1 not found");
		render(() => <BrowserTab tab={{ ...tab, attachId: "1" }} />);
		expect(await screen.findByText("This page is closed")).toBeTruthy();
		expect(client.browserOpen).not.toHaveBeenCalled();
		// Opening again must start a fresh page, never re-attach to the dead one.
		fireEvent.click(screen.getByText("Open again"));
		await waitFor(() => expect(client.browserOpen).toHaveBeenCalledWith(tab.url, undefined));
		await waitFor(() => expect(screen.queryByText("This page is closed")).toBeNull());
	});

	// Catches: a backend close event leaving the old "could not be started" error or a live-looking canvas.
	it("shows the closed state when the backend page closes", async () => {
		render(() => <BrowserTab tab={tab} />);
		await opened();
		emit({ type: "closed" });
		expect(await screen.findByText("This page is closed")).toBeTruthy();
		expect(screen.queryByText("The browser could not be started")).toBeNull();
	});

	// Catches: a refused navigation (e.g. TUIC's own interface) failing with only a log line.
	it("shows why a navigation was refused while the page stays open", async () => {
		vi.mocked(client.browserNavigate).mockRejectedValueOnce("TUICommander cannot open its own interface");
		const warn = vi.spyOn(appLogger, "warn").mockImplementation(() => {});
		render(() => <BrowserTab tab={tab} />);
		await opened();
		const address = screen.getByLabelText("Address");
		fireEvent.input(address, { target: { value: "localhost:9876" } });
		fireEvent.keyDown(address, { key: "Enter" });
		expect(await screen.findByText("TUICommander cannot open its own interface")).toBeTruthy();
		expect(warn).toHaveBeenCalledWith("app", "browser: navigate failed", expect.anything());
		expect(screen.queryByText("This page is closed")).toBeNull();
		emit({ type: "notice", message: "link refused" });
		expect(await screen.findByText("link refused")).toBeTruthy();
	});

	it("ignores a failed navigation when a newer navigation already succeeded", async () => {
		let fail!: (error: Error) => void;
		const warn = vi.spyOn(appLogger, "warn").mockImplementation(() => {});
		vi.mocked(client.browserNavigate).mockImplementationOnce(
			() =>
				new Promise((_, reject) => {
					fail = reject;
				}),
		);
		render(() => <BrowserTab tab={tab} />);
		await opened();
		const address = screen.getByLabelText("Address");
		for (const url of ["example.com/old", "example.com/new"]) {
			fireEvent.input(address, { target: { value: url } });
			fireEvent.keyDown(address, { key: "Enter" });
		}
		const newerReply = vi.mocked(client.browserNavigate).mock.results[1];
		expect(newerReply?.type).toBe("return");
		await newerReply.value;
		const designCalls = vi.mocked(client.browserDesign).mock.calls.length;
		try {
			fail(new Error("Old navigation failed"));
			await waitFor(() => expect(warn).toHaveBeenCalledWith("app", "browser: navigate failed", expect.any(Error)));
			expect(client.browserDesign).toHaveBeenCalledTimes(designCalls);
			expect(screen.queryByText(/Old navigation failed/)).toBeNull();
		} finally {
			warn.mockRestore();
		}
	});

	it("closes the backend page when the tab unmounts", async () => {
		const { unmount } = render(() => <BrowserTab tab={tab} />);
		await opened();
		unmount();
		expect(client.browserClose).toHaveBeenCalledWith("b1");
	});

	// Catches: the Pick button not arming the backend, or the cards panel missing next to the canvas.
	it("arms one pick from the toolbar and lists the cards the backend reports", async () => {
		render(() => <BrowserTab tab={tab} />);
		await opened();
		expect(screen.queryByTestId("design-panel")).toBeNull();
		vi.mocked(client.browserDesign).mockResolvedValueOnce({ armed: true, cards: [] });
		fireEvent.click(screen.getByLabelText("Pick an element"));
		await waitFor(() => expect(client.browserDesign).toHaveBeenCalledWith("b1", { op: "arm", on: true }));
		expect(await screen.findByTestId("design-panel")).toBeTruthy();
		emit({
			type: "design",
			armed: false,
			cards: [{ id: "c1", tag: "button", selector: "#save", url: "http://localhost:5173/", comment: "" }],
		});
		expect(await screen.findByText("#save")).toBeTruthy();
	});
});
