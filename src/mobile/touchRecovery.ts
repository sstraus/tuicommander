// Native iOS recordings: 500 delivered clicks arrived 0–181 ms after pointerup.
// Leave those clicks alone; recover only a completed contact that has no click.
const CLICK_WAIT_MS = 250;
const MAX_PRESS_MS = 450; // Below the composer's 500 ms Queue long press.
const MAX_RECOVERY_AGE_MS = 1000;
const MAX_UNACKNOWLEDGED = 64;
const CONTROL = 'button,[role="button"],[role="menuitem"]';
const NATIVE_DEFAULT =
	'input,select,textarea,a[href],label,[contenteditable]:not([contenteditable="false"]),[data-mobile-native-click]';

function controlAt(node: EventTarget | null): HTMLElement | null {
	if (!(node instanceof Element) || node.closest(NATIVE_DEFAULT)) return null;
	const control = node.closest<HTMLElement>(CONTROL);
	if (!control || control.closest(NATIVE_DEFAULT)) return null;
	// Do not synthesize form submission/reset or other native form defaults.
	if (control instanceof HTMLButtonElement && control.form && control.type !== "button") return null;
	return control;
}

function available(control: HTMLElement): boolean {
	return (
		control.isConnected && !control.matches(":disabled") && !control.closest('[aria-disabled="true"],[inert],[hidden]')
	);
}

/** Installed once by the mobile root, including its document-level dialog hosts. */
export function installMobileTouchRecovery(doc: Document = document): () => void {
	type Contact = {
		id: number;
		control: HTMLElement;
		x: number;
		y: number;
		started: number;
		released?: { at: number; x: number; y: number };
	};
	let contact: Contact | undefined;
	let timer: ReturnType<typeof setTimeout> | undefined;
	const fingers = new Set<number>();
	// Do not expire a recovered gesture merely because its native click is late.
	// Bound retention by failing closed when full; normal native clicks still work.
	const recovered = new Set<number>();
	const observer = new MutationObserver((records) => inspectMutations(records));
	const selection = () => doc.getSelection()?.isCollapsed === false;

	function cancel() {
		clearTimeout(timer);
		timer = undefined;
		contact = undefined;
		observer.disconnect();
	}

	function inspectMutations(records: MutationRecord[]) {
		const target = contact?.control;
		if (!target) return;
		for (const record of records) {
			if (
				(record.type === "attributes" && record.target instanceof Element && record.target.contains(target)) ||
				Array.from(record.removedNodes).some((node) => node === target || node.contains(target))
			) {
				cancel();
				return;
			}
		}
	}

	function checkPrevented(event: Event) {
		const current = contact;
		// Check after target/delegated handlers have had their opportunity to veto.
		queueMicrotask(() => {
			if (contact === current && event.defaultPrevented) cancel();
		});
	}

	function recover(current: Contact) {
		inspectMutations(observer.takeRecords());
		if (contact !== current || !current.released) return;
		const allowed =
			available(current.control) &&
			!selection() &&
			performance.now() - current.released.at < MAX_RECOVERY_AGE_MS &&
			controlAt(doc.elementFromPoint(current.released.x, current.released.y)) === current.control;
		cancel();
		if (!allowed) return;
		// Register before invoking: the existing handler may remove the control.
		recovered.add(current.id);
		current.control.click();
	}

	function down(event: PointerEvent) {
		// A rapid next press must not discard an already completed action.
		if (event.isTrusted && contact?.released) recover(contact);
		cancel();
		// A new native down starts a new gesture if the browser reuses an ID,
		// including a physical mouse that receives a former touch ID.
		if (event.isTrusted) recovered.delete(event.pointerId);
		if (event.pointerType !== "touch") return;
		fingers.add(event.pointerId);
		if (!event.isTrusted || !event.isPrimary || fingers.size !== 1 || event.button !== 0 || selection()) return;
		const control = controlAt(event.target);
		if (!control || !available(control) || recovered.size >= MAX_UNACKNOWLEDGED) return;
		contact = { id: event.pointerId, control, x: event.clientX, y: event.clientY, started: performance.now() };
		observer.observe(doc.documentElement, {
			subtree: true,
			childList: true,
			attributes: true,
			attributeFilter: ["disabled", "aria-disabled", "inert", "hidden"],
		});
		checkPrevented(event);
	}

	function move(event: PointerEvent) {
		if (!contact || event.pointerId !== contact.id) return;
		if (Math.hypot(event.clientX - contact.x, event.clientY - contact.y) > 8) cancel();
		else checkPrevented(event);
	}

	function up(event: PointerEvent) {
		fingers.delete(event.pointerId);
		const current = contact;
		if (!current || event.pointerId !== current.id) return;
		inspectMutations(observer.takeRecords());
		if (
			contact !== current ||
			!event.isTrusted ||
			fingers.size !== 0 ||
			performance.now() - current.started >= MAX_PRESS_MS ||
			Math.hypot(event.clientX - current.x, event.clientY - current.y) > 8 ||
			controlAt(doc.elementFromPoint(event.clientX, event.clientY)) !== current.control ||
			!available(current.control) ||
			selection()
		) {
			cancel();
			return;
		}
		current.released = { at: performance.now(), x: event.clientX, y: event.clientY };
		checkPrevented(event);
		timer = setTimeout(() => recover(current), CLICK_WAIT_MS);
	}

	function pointerCancel(event: PointerEvent) {
		fingers.delete(event.pointerId);
		cancel();
	}

	function touch(event: TouchEvent) {
		if (event.touches.length > 1) cancel();
		else checkPrevented(event);
	}

	function click(event: MouseEvent) {
		// Keyboard, assistive activation and click() have detail 0. Never swallow them.
		// iOS's compatibility click is trusted and has the touch ID but type "mouse".
		const id = "pointerId" in event ? (event as PointerEvent).pointerId : -1;
		if (event.isTrusted && event.detail > 0 && recovered.delete(id)) {
			event.preventDefault();
			event.stopImmediatePropagation();
			return;
		}
		if (contact && controlAt(event.target) === contact.control) cancel();
	}

	function reset() {
		cancel();
		fingers.clear();
	}

	function selectionChanged() {
		if (selection()) cancel();
	}
	const listeners: Array<[string, EventListener]> = [
		["pointerdown", down as EventListener],
		["pointermove", move as EventListener],
		["pointerup", up as EventListener],
		["pointercancel", pointerCancel as EventListener],
		["touchstart", touch as EventListener],
		["touchmove", touch as EventListener],
		["touchend", touch as EventListener],
		["touchcancel", reset],
		["scroll", cancel],
		["contextmenu", cancel],
		["keydown", cancel],
		["selectionchange", selectionChanged],
		["visibilitychange", reset],
		["click", click as EventListener],
	];
	for (const [type, handler] of listeners) doc.addEventListener(type, handler, true);
	const view = doc.defaultView;
	view?.addEventListener("blur", reset);
	view?.addEventListener("pagehide", reset);
	view?.visualViewport?.addEventListener("scroll", cancel);
	view?.visualViewport?.addEventListener("resize", cancel);
	return () => {
		cancel();
		fingers.clear();
		recovered.clear();
		for (const [type, handler] of listeners) doc.removeEventListener(type, handler, true);
		view?.removeEventListener("blur", reset);
		view?.removeEventListener("pagehide", reset);
		view?.visualViewport?.removeEventListener("scroll", cancel);
		view?.visualViewport?.removeEventListener("resize", cancel);
	};
}
