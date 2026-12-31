import { onCleanup, onMount } from "solid-js";
import { isOnActivatableControl } from "../utils/enterKey";

// Centralized modal/dialog Escape handling.
//
// Problem: modals used to each wire their own `Escape` key handler, inconsistently
// (some at document-capture with stopPropagation, most not). When a modal did NOT
// stop propagation, Escape bubbled to the focused terminal's keyInputRef keydown
// listener, which wrote ESC to the PTY — so closing a modal with Escape ALSO sent
// ESC to the agent underneath.
//
// Fix: a single document-level CAPTURE keydown listener owns Escape whenever any
// modal is open. Capture fires before the event reaches the terminal's keyInputRef
// (a descendant), so stopPropagation there guarantees the terminal never sees the
// ESC. The top-most modal's close handler runs instead. Modals just register on
// mount and unregister on cleanup — no per-modal key handling needed.
//
// A modal that passes its root element also owns the keyboard focus: the focus moves
// to the root on open, Tab cycles inside it, and the previous element gets it back on
// close. The root itself is focused, never a button or a field, because a modal can
// open by itself while the user types: those keys must neither reach the terminal
// nor answer the modal.

interface ModalOptions {
	/** For a modal that opens by itself: Enter does nothing until the user moves the focus into it. */
	ignoreEnter?: boolean;
}

interface ModalEntry extends ModalOptions {
	id: number;
	/** Absent: Escape does not close this modal and stays with its controls. */
	close?: () => void;
	root?: () => HTMLElement | undefined;
}

const TAB_STOPS =
	'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, [contenteditable="true"], [tabindex]';

let stack: ModalEntry[] = [];
let nextId = 1;
let listenerInstalled = false;
/** Asked for the focus while a modal held it; gets it when the last such modal closes. */
let waitingForFocus: HTMLElement | undefined;

/** Move the focus one stop inside `root`. The browser default is not enough: WebKit
 *  skips buttons unless the system keyboard navigation is on, so it leaves the modal. */
export function cycleFocus(root: HTMLElement, backwards: boolean) {
	const stops = [...root.querySelectorAll<HTMLElement>(TAB_STOPS)].filter(
		(el) => el.getAttribute("tabindex") !== "-1" && el.checkVisibility?.({ visibilityProperty: true }) !== false,
	);
	const current = stops.indexOf(document.activeElement as HTMLElement);
	const next = backwards ? (current <= 0 ? stops.length : current) - 1 : (current + 1) % stops.length;
	(stops[next] ?? root).focus();
}

/** Tab from inside the modal goes to its controls first: a slash menu or a key capture may use it. */
function handleTab(e: KeyboardEvent) {
	if (e.key !== "Tab" || e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented) return;
	const root = stack.findLast((modal) => modal.root)?.root?.();
	if (!root) return;
	const inside = root.contains(e.target as Node);
	if (inside && e.eventPhase === Event.CAPTURING_PHASE) return;
	e.preventDefault();
	e.stopPropagation();
	cycleFocus(root, e.shiftKey);
}

function handleCaptureKeydown(e: KeyboardEvent) {
	if (stack.length === 0) return;
	const top = stack.at(-1)!;
	handleTab(e);
	if (e.key === "Enter" && top.ignoreEnter) {
		const root = top.root?.();
		const inside = e.target !== root && root?.contains(e.target as Node);
		if (inside || isOnActivatableControl(e)) return;
		// Also keeps it from a dialog underneath, which confirms on a document-level Enter.
		e.preventDefault();
		e.stopPropagation();
		return;
	}
	if (e.key !== "Escape" || !top.close) return;
	// Consume the event before it can reach the terminal (or any other handler):
	// a modal is open, so Escape belongs to it and nothing else.
	e.preventDefault();
	e.stopPropagation();
	top.close();
}

function ensureListener() {
	if (listenerInstalled || typeof document === "undefined") return;
	document.addEventListener("keydown", handleCaptureKeydown, true);
	document.addEventListener("keydown", handleTab);
	listenerInstalled = true;
}

/**
 * Register an open modal. Returns an id to unregister with. While at least one
 * modal is registered, Escape is captured globally and routed to the top-most
 * modal's `close` handler instead of propagating (e.g. to the terminal).
 */
export function pushModal(close?: () => void, root?: ModalEntry["root"], options: ModalOptions = {}): number {
	ensureListener();
	const id = nextId++;
	stack.push({ id, close, root, ...options });
	return id;
}

/** Unregister a previously-pushed modal by id. Safe to call more than once. */
export function popModal(id: number): void {
	stack = stack.filter((m) => m.id !== id);
}

/** True when at least one modal is open (Escape is being intercepted). */
export function anyModalOpen(): boolean {
	return stack.length > 0;
}

/** True when an open modal owns the keyboard focus, so nothing behind it may take input. */
export function modalHoldsFocus(): boolean {
	return stack.some((modal) => modal.root);
}

/** The browser leaves the insertion point in the old field when a non-editable element takes the focus.
 *  Text that comes without a key event (input method, dictation, text expander) then goes to that field.
 *  A selection of page text stays, so the user can still copy it. */
function dropInsertionPoint() {
	const selection = document.getSelection();
	const inField = document.activeElement?.matches('input, textarea, [contenteditable="true"]');
	if (inField || selection?.type === "Caret") selection?.removeAllRanges();
}

/**
 * For code that focuses a terminal or its composer without a click on it: a tab that
 * became visible, a closed neighbour, a composer that keeps the caret. True when an
 * open modal holds the focus; `element` then gets it when the modal closes.
 */
export function deferFocusBehindModal(element: HTMLElement): boolean {
	const holders = stack.filter((modal) => modal.root);
	if (!holders.length || holders.some((modal) => modal.root?.()?.contains(element))) return false;
	waitingForFocus = element;
	return true;
}

/**
 * Solid hook: register `close` as the current component's modal for as long as it
 * is mounted. Call once in a modal component's setup with its close/dismiss action.
 * Escape (via the global capture listener) will invoke the top-most open modal's
 * `close` and stop the event from reaching the terminal underneath.
 *
 * Pass `root` to also hold the keyboard focus in the modal. It is read after render,
 * so a component can register in its setup. When an action of the modal navigates,
 * close the modal first: the returned focus would otherwise activate the old terminal.
 */
export function registerModal(close?: () => void, root?: () => HTMLElement | undefined, options?: ModalOptions): void {
	const id = pushModal(close, root, options);
	const previous = root && document.activeElement;
	let element: HTMLElement | undefined;
	if (root)
		onMount(() => {
			element = root();
			if (!element) return;
			element.tabIndex = -1;
			element.style.outline = "none";
			dropInsertionPoint();
			element.focus({ preventScroll: true });
		});
	onCleanup(() => {
		popModal(id);
		let waiting: HTMLElement | undefined;
		if (!modalHoldsFocus()) {
			waiting = waitingForFocus;
			waitingForFocus = undefined;
		}
		if (!element) return;
		// Leave the focus alone when something outside the modal claimed it meanwhile.
		const active = document.activeElement;
		if (active && active !== document.body && !element.contains(active)) return;
		for (const target of [waiting, previous]) {
			if (!(target instanceof HTMLElement) || target === document.body || !target.isConnected) continue;
			target.focus({ preventScroll: true });
			// A hidden target refuses the focus.
			if (document.activeElement !== active) return;
		}
		// The next question in the same dialog must not inherit a focused button.
		if (active instanceof HTMLElement) active.blur();
	});
}

/** Test-only: reset internal state between cases. */
export function __resetModalStackForTest(): void {
	stack = [];
	nextId = 1;
	waitingForFocus = undefined;
}
