import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiInput } from "./browserClient";
import { attachEventBridge } from "./eventBridge";

describe("attachEventBridge", () => {
	let canvas: HTMLCanvasElement;
	let sent: UiInput[];
	let detach: () => void;
	const readClipboard = vi.fn(async () => "pasted text");
	const onContextMenu = vi.fn();

	beforeEach(() => {
		sent = [];
		canvas = document.createElement("canvas");
		document.body.append(canvas);
		detach = attachEventBridge(canvas, { send: (i) => sent.push(i), readClipboard, onContextMenu });
	});
	afterEach(() => {
		detach();
		canvas.remove();
	});

	const key = (init: KeyboardEventInit) => {
		const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
		canvas.dispatchEvent(e);
		return e;
	};

	// happy-dom's CompositionEvent drops `data`; a plain event carries it the same way.
	const composition = (type: string, data: string) =>
		canvas.dispatchEvent(Object.assign(new Event(type, { bubbles: true }), { data }));

	it("does not forward a TUIC global shortcut to the page and leaves it to the document handler", () => {
		const seenByDocument = vi.fn();
		document.addEventListener("keydown", seenByDocument);
		// Both modifiers resolve to the platform "cmd" combo on macOS and elsewhere.
		const e = key({ key: "p", code: "KeyP", metaKey: true, ctrlKey: true, shiftKey: true });
		document.removeEventListener("keydown", seenByDocument);
		expect(sent).toEqual([]);
		expect(e.defaultPrevented).toBe(false);
		expect(seenByDocument).toHaveBeenCalled();
	});

	it("forwards ordinary keys raw and keeps Tab inside the page", () => {
		const e = key({ key: "Tab", code: "Tab" });
		expect(e.defaultPrevented).toBe(true);
		expect(sent).toEqual([{ type: "key", kind: "down", key: "Tab", code: "Tab", repeat: false, mods: 0 }]);
	});

	it("turns composition into Ime events and never into Key chars", () => {
		key({ key: "Process", code: "KeyA", isComposing: true });
		composition("compositionupdate", "か");
		composition("compositionend", "漢");
		expect(sent).toEqual([
			{ type: "ime", text: "か", done: false },
			{ type: "ime", text: "漢", done: true },
		]);
	});

	it("maps Cmd/Ctrl+C to Copy and Cmd/Ctrl+V to Paste with the OS clipboard text", async () => {
		key({ key: "c", code: "KeyC", ctrlKey: true, metaKey: true });
		key({ key: "v", code: "KeyV", ctrlKey: true, metaKey: true });
		await vi.waitFor(() => expect(sent).toHaveLength(2));
		expect(sent).toEqual([{ type: "copy" }, { type: "paste", text: "pasted text" }]);
	});

	it("sends wheel deltas in pixels, converting line mode", () => {
		const e = new WheelEvent("wheel", { deltaY: 3, deltaMode: 1, cancelable: true });
		canvas.dispatchEvent(e);
		expect(e.defaultPrevented).toBe(true);
		expect(sent[0]).toMatchObject({ type: "wheel", dx: 0, dy: 48 });
	});

	it("reports a right click as ContextMenu and suppresses the native menu", () => {
		const e = new MouseEvent("contextmenu", { clientX: 5, clientY: 6, cancelable: true });
		canvas.dispatchEvent(e);
		expect(e.defaultPrevented).toBe(true);
		expect(sent[0]).toMatchObject({ type: "context_menu" });
		expect(onContextMenu).toHaveBeenCalledWith(expect.objectContaining({ clientX: 5, clientY: 6 }));
	});

	it("flushes a coalesced move before the next click so the click lands where the pointer is", () => {
		canvas.dispatchEvent(new MouseEvent("mousemove", { clientX: 10, clientY: 10 }));
		canvas.dispatchEvent(new MouseEvent("mousedown", { clientX: 10, clientY: 10, button: 0, buttons: 1, detail: 2 }));
		expect(sent.map((i) => (i.type === "pointer" ? i.kind : i.type))).toEqual(["move", "down"]);
		expect(sent[1]).toMatchObject({ button: "left", buttons: 1, clicks: 2 });
	});
});

describe("attachEventBridge with a textarea key proxy", () => {
	it("routes IME through the proxy when the canvas is focused, with no doubled Key chars and a cleared proxy", () => {
		const canvas = document.createElement("canvas");
		canvas.tabIndex = 0;
		const proxy = document.createElement("textarea");
		document.body.append(canvas, proxy);
		const sent: UiInput[] = [];
		const detach = attachEventBridge(canvas, {
			send: (i) => sent.push(i),
			readClipboard: async () => "",
			onContextMenu: () => {},
			keyTarget: proxy,
		});
		canvas.focus();
		expect(document.activeElement).toBe(proxy);

		const fire = (type: string, init: Record<string, unknown>) =>
			proxy.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), init));
		fire("keydown", { key: "Process", code: "KeyK", keyCode: 229, isComposing: true });
		fire("compositionupdate", { data: "に" });
		proxy.value = "にほん";
		fire("compositionend", { data: "にほん" });
		fire("keyup", { key: "Enter", code: "Enter", keyCode: 13, isComposing: true });

		expect(sent).toEqual([
			{ type: "ime", text: "に", done: false },
			{ type: "ime", text: "にほん", done: true },
		]);
		expect(proxy.value).toBe("");
		// canvas itself no longer carries key listeners
		canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }));
		expect(sent).toHaveLength(2);
		detach();
		canvas.remove();
		proxy.remove();
	});
});
