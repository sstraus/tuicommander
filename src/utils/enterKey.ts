/** True when a keydown comes from a focused button or link. Enter there is the
 *  control's own activation: a document-level Enter handler must leave it alone,
 *  otherwise `preventDefault` cancels the click and the dialog's default action
 *  runs instead of the control the user focused. */
export function isOnActivatableControl(event: KeyboardEvent): boolean {
	return event.target instanceof Element && event.target.closest("button, a[href]") !== null;
}

/** True while an IME composition is active. The Enter that commits a composition
 *  must not also trigger the surrounding action. Some engines report
 *  `isComposing: false` on that final keydown, so `keyCode 229` is checked too. */
export function isImeComposing(event: KeyboardEvent): boolean {
	return event.isComposing || event.keyCode === 229;
}
