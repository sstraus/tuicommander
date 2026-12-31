import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { markdownProviderRegistry } from "../../../plugins/markdownProviderRegistry";
import { MarkdownTab } from "../MarkdownTab";

let frames: Map<number, FrameRequestCallback>;
let observers: Set<ResizeObserverCallback>;

beforeEach(() => {
	frames = new Map();
	observers = new Set();
	let nextFrame = 0;
	vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
		frames.set(++nextFrame, callback);
		return nextFrame;
	});
	vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
	vi.stubGlobal(
		"ResizeObserver",
		class {
			constructor(private callback: ResizeObserverCallback) {}
			observe() {
				observers.add(this.callback);
			}
			disconnect() {
				observers.delete(this.callback);
			}
			unobserve() {
				this.disconnect();
			}
		},
	);
});

afterEach(() => {
	cleanup();
	vi.unstubAllGlobals();
});

function paint() {
	const pending = [...frames.values()];
	frames.clear();
	for (const callback of pending) callback(0);
}

async function openDocument(initialHeight = 300) {
	const provider = markdownProviderRegistry.register("scroll-restore", {
		provideContent: async () => "# Delayed layout\n\n![Slow image](data:image/png;base64,AA==)",
	});
	const saved: number[] = [];
	const view = render(() => (
		<MarkdownTab
			tab={{ id: "scroll-restore", type: "virtual", title: "Document", contentUri: "scroll-restore:one" }}
			initialScrollTop={800}
			onSaveScroll={(top) => saved.push(top)}
		/>
	));
	await waitFor(() => expect(view.getByText("Delayed layout")).toBeVisible());
	const content = view.container.querySelector<HTMLElement>("#markdown-content");
	if (!content?.parentElement) throw new Error("Missing rendered document");
	const scroller = content.parentElement;
	let height = initialHeight;
	let top = 0;
	// The DOM test environment has no layout: model the browser's scroll-range clamp.
	Object.defineProperties(scroller, {
		clientHeight: { get: () => 200 },
		scrollHeight: { get: () => height },
		scrollTop: {
			get: () => top,
			set: (value: number) => {
				top = Math.max(0, Math.min(value, height - 200));
			},
		},
	});
	paint();
	return {
		scroller,
		saved,
		grow() {
			height = 1400;
			for (const callback of [...observers]) callback([], {} as ResizeObserver);
			paint();
		},
		dispose() {
			view.unmount();
			provider.dispose();
		},
	};
}

test("reaches the saved position when content grows after the first restore frame", async () => {
	const document = await openDocument();
	try {
		expect(document.scroller.scrollTop).toBe(100);
		fireEvent.scroll(document.scroller);
		document.grow();
		expect(document.scroller.scrollTop).toBe(800);
		fireEvent.scroll(document.scroller);
		expect(document.saved).toEqual([800]);
	} finally {
		document.dispose();
	}
});

test.each(["wheel", "touch", "keyboard"])(
	"%s input ends pending restoration before delayed content grows",
	async (input) => {
		const document = await openDocument();
		try {
			if (input === "wheel") fireEvent.wheel(document.scroller, { deltaY: -40 });
			else if (input === "touch") fireEvent.touchStart(document.scroller);
			else fireEvent.keyDown(document.scroller, { key: "PageUp" });
			document.scroller.scrollTop = 60;
			fireEvent.scroll(document.scroller);
			document.grow();
			expect(document.scroller.scrollTop).toBe(60);
			expect(document.saved).toEqual([60]);
		} finally {
			document.dispose();
		}
	},
);

test("scrollbar movement ends pending restoration", async () => {
	const document = await openDocument();
	try {
		document.scroller.scrollTop = 25;
		fireEvent.scroll(document.scroller);
		document.grow();
		expect(document.scroller.scrollTop).toBe(25);
		expect(document.saved).toEqual([25]);
	} finally {
		document.dispose();
	}
});

test("unmount stops pending restoration from moving a detached document", async () => {
	const document = await openDocument();
	document.dispose();
	document.grow();
	expect(document.scroller.scrollTop).toBe(100);
});
