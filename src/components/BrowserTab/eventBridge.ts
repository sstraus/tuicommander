import { eventToCombo } from "../../hooks/useKeyboardShortcuts";
import { keybindingsStore } from "../../stores/keybindings";
import {
	MOD_ALT,
	MOD_CTRL,
	MOD_META,
	MOD_SHIFT,
	type PointerButton,
	type PointerKind,
	type UiInput,
} from "./browserClient";

export interface EventBridgeOptions {
	send: (input: UiInput) => void;
	/** OS clipboard text, for Cmd/Ctrl+V. */
	readClipboard: () => Promise<string>;
	/** Called with canvas-relative and viewport coordinates when the user right-clicks. */
	onContextMenu: (at: { x: number; y: number; clientX: number; clientY: number }) => void;
	/**
	 * Focus-receiving, off-screen editable element that owns keyboard and IME input.
	 * A canvas is not editable, so WebKit raises no composition events on it; focusing
	 * the canvas hands focus to this element instead.
	 */
	keyTarget?: HTMLElement;
	/** True when the key event is a TUIC global shortcut that must not reach the page. */
	isTuicShortcut?: (event: KeyboardEvent) => boolean;
}

const BUTTONS: readonly PointerButton[] = ["left", "middle", "right", "back", "forward"];
const LINE_PX = 16;

function mods(e: KeyboardEvent | MouseEvent | WheelEvent): number {
	return (
		(e.altKey ? MOD_ALT : 0) | (e.ctrlKey ? MOD_CTRL : 0) | (e.metaKey ? MOD_META : 0) | (e.shiftKey ? MOD_SHIFT : 0)
	);
}

/** A key combo bound to a TUIC action (palette, tab switch, close tab, …). */
export function isTuicShortcut(e: KeyboardEvent): boolean {
	if (!e.metaKey && !e.ctrlKey && !e.altKey) return false;
	const combo = eventToCombo(e);
	return combo !== "" && keybindingsStore.getActionForCombo(combo) !== undefined;
}

/**
 * Translate DOM events on the canvas into normalized `UiInput` values in CSS
 * pixels. Returns a function that detaches every listener.
 */
export function attachEventBridge(canvas: HTMLCanvasElement, opts: EventBridgeOptions): () => void {
	const keys: HTMLElement = opts.keyTarget ?? canvas;
	const shortcut = opts.isTuicShortcut ?? isTuicShortcut;
	let pendingMove: UiInput | undefined;
	let moveFrame = 0;

	const at = (e: MouseEvent) => {
		const rect = canvas.getBoundingClientRect();
		return { x: e.clientX - rect.left, y: e.clientY - rect.top };
	};
	const flushMove = () => {
		if (moveFrame) cancelAnimationFrame(moveFrame);
		moveFrame = 0;
		if (pendingMove) opts.send(pendingMove);
		pendingMove = undefined;
	};
	const pointer = (kind: PointerKind, e: MouseEvent): UiInput => ({
		type: "pointer",
		kind,
		...at(e),
		button: kind === "move" || kind === "leave" ? "none" : (BUTTONS[e.button] ?? "none"),
		buttons: e.buttons,
		clicks: Math.min(3, Math.max(1, e.detail || 1)),
		mods: mods(e),
	});

	const onMove = (e: MouseEvent) => {
		// Coalesce to one move per frame: a 1 kHz mouse must not become 1 kHz IPC.
		pendingMove = pointer("move", e);
		if (!moveFrame) moveFrame = requestAnimationFrame(flushMove);
	};
	const onDown = (e: MouseEvent) => {
		canvas.focus();
		flushMove();
		opts.send(pointer("down", e));
	};
	const onUp = (e: MouseEvent) => {
		flushMove();
		opts.send(pointer("up", e));
	};
	const onLeave = (e: MouseEvent) => {
		flushMove();
		opts.send(pointer("leave", e));
	};
	const onWheel = (e: WheelEvent) => {
		e.preventDefault();
		const scale = e.deltaMode === 1 ? LINE_PX : e.deltaMode === 2 ? canvas.clientHeight : 1;
		opts.send({ type: "wheel", ...at(e), dx: e.deltaX * scale, dy: e.deltaY * scale, mods: mods(e) });
	};
	const onContextMenu = (e: MouseEvent) => {
		e.preventDefault();
		const p = at(e);
		opts.send({ type: "context_menu", ...p });
		opts.onContextMenu({ ...p, clientX: e.clientX, clientY: e.clientY });
	};

	const primary = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey;
	const onKeyDown = (e: KeyboardEvent) => {
		// Composition owns the keystroke; its text arrives through compositionend.
		if (e.isComposing || e.keyCode === 229) return;
		if (shortcut(e)) return; // let the document-level TUIC handler see it
		if (primary(e)) {
			const key = e.key.toLowerCase();
			if (key === "c" || key === "x") {
				e.preventDefault();
				opts.send({ type: key === "c" ? "copy" : "cut" });
				return;
			}
			if (key === "v") {
				e.preventDefault();
				opts.readClipboard().then(
					(text) => opts.send({ type: "paste", text }),
					() => {},
				);
				return;
			}
		}
		e.preventDefault(); // keeps Tab, arrows and Space inside the page
		opts.send({ type: "key", kind: "down", key: e.key, code: e.code, repeat: e.repeat, mods: mods(e) });
	};
	const onKeyUp = (e: KeyboardEvent) => {
		if (e.isComposing || e.keyCode === 229 || shortcut(e)) return;
		e.preventDefault();
		opts.send({ type: "key", kind: "up", key: e.key, code: e.code, repeat: false, mods: mods(e) });
	};
	const onCompositionUpdate = (e: CompositionEvent) => opts.send({ type: "ime", text: e.data, done: false });
	const onCompositionEnd = (e: CompositionEvent) => {
		opts.send({ type: "ime", text: e.data, done: true });
		if (keys instanceof HTMLTextAreaElement) keys.value = ""; // the page owns the text, not the proxy
	};
	const onCanvasFocus = () => {
		if (keys !== canvas) keys.focus();
	};

	const listeners: [string, EventListener, AddEventListenerOptions?, "keys"?][] = [
		["mousemove", onMove as EventListener],
		["mousedown", onDown as EventListener],
		["mouseup", onUp as EventListener],
		["mouseleave", onLeave as EventListener],
		["wheel", onWheel as EventListener, { passive: false }],
		["contextmenu", onContextMenu as EventListener],
		["keydown", onKeyDown as EventListener, undefined, "keys"],
		["keyup", onKeyUp as EventListener, undefined, "keys"],
		["compositionupdate", onCompositionUpdate as EventListener, undefined, "keys"],
		["compositionend", onCompositionEnd as EventListener, undefined, "keys"],
	];
	for (const [name, fn, o, on] of listeners) (on ? keys : canvas).addEventListener(name, fn, o);
	canvas.addEventListener("focus", onCanvasFocus);
	// Keyboard context-menu requests can target the focused input proxy, not the canvas.
	if (keys !== canvas) keys.addEventListener("contextmenu", onContextMenu);
	return () => {
		for (const [name, fn, o, on] of listeners) (on ? keys : canvas).removeEventListener(name, fn, o);
		canvas.removeEventListener("focus", onCanvasFocus);
		if (keys !== canvas) keys.removeEventListener("contextmenu", onContextMenu);
		if (moveFrame) cancelAnimationFrame(moveFrame);
	};
}
