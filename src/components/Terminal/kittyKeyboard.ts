/**
 * Modified-key encodings negotiated by the program: the Kitty keyboard protocol
 * (`kittySequenceForKey`) and xterm modifyOtherKeys (`modifyOtherKeysSequence`).
 * `modifiedKeySequence` picks one from the frame's key-encoding modes.
 *
 * Kitty keyboard protocol (flag 1: disambiguate) — key encoding for the frontend.
 *
 * When a PTY application requests enhanced keyboard mode via CSI > 1 u,
 * we intercept specific keys and encode them as CSI keycode ; modifier u
 * instead of letting xterm.js send legacy byte sequences.
 *
 * Scope: Enter, Tab, Backspace (only when modifiers held), Escape (always).
 * Regular keys and function keys are left to xterm.js default handling.
 */

/** Unicode codepoints for keys handled by kitty protocol */
const KEY_ENTER = 13;
const KEY_TAB = 9;
const KEY_BACKSPACE = 127;
const KEY_ESCAPE = 27;

/**
 * Encode a keyboard event as a kitty CSI u sequence if applicable.
 *
 * Returns the CSI sequence string to send to the PTY, or null if the key
 * should be handled by xterm.js legacy encoding.
 */
export function kittySequenceForKey(
	key: string,
	shiftKey: boolean,
	altKey: boolean,
	ctrlKey: boolean,
	metaKey: boolean,
): string | null {
	// Meta (Cmd on macOS) is never intercepted — pass through to OS
	if (metaKey) return null;

	// Map key name to codepoint
	let codepoint: number;
	switch (key) {
		case "Enter":
			codepoint = KEY_ENTER;
			break;
		case "Tab":
			codepoint = KEY_TAB;
			break;
		case "Backspace":
			codepoint = KEY_BACKSPACE;
			break;
		case "Escape":
			codepoint = KEY_ESCAPE;
			break;
		default:
			return null; // Not a key we handle
	}

	// Per kitty spec: Enter/Tab/Backspace without modifiers use legacy encoding
	if (codepoint !== KEY_ESCAPE && !shiftKey && !altKey && !ctrlKey) {
		return null;
	}

	// Modifier encoding per kitty spec: 1 + (shift?1:0) + (alt?2:0) + (ctrl?4:0)
	const mod = 1 + (shiftKey ? 1 : 0) + (altKey ? 2 : 0) + (ctrlKey ? 4 : 0);

	// CSI keycode ; modifier u  (omit modifier parameter when mod === 1, i.e. no modifiers)
	if (mod === 1) {
		return `\x1b[${codepoint}u`;
	}
	return `\x1b[${codepoint};${mod}u`;
}

/**
 * Encode a modified key for xterm modifyOtherKeys (`CSI > 4 ; level m`) in the
 * default formatOtherKeys=0 form, `CSI 27 ; modifier ; code ~`.
 *
 * Same key scope as the Kitty encoder: Enter, Tab, Backspace, Escape. Which
 * modifiers each level reports follows xterm's table (vte
 * `doc/modifyOtherKeys-example.txt`): level 1 leaves the keys with well-known
 * legacy meaning alone (Backspace, Escape without Alt); level 2 reports them
 * too, except Ctrl+Backspace (xterm's backarrow key) and Shift+Tab (CSI Z).
 * Unmodified keys and level 0 return null: the legacy encoding applies.
 *
 * DEFERRED (2026-11-23) — Ctrl/Alt+printable keys and Space at level 2. No
 * recorded harness needs them, and the macOS Ctrl+letter path runs before
 * this encoder; add them with a harness that does.
 */
export function modifyOtherKeysSequence(
	key: string,
	shiftKey: boolean,
	altKey: boolean,
	ctrlKey: boolean,
	metaKey: boolean,
	level: number,
): string | null {
	if (metaKey || level < 1) return null;
	const mod = 1 + (shiftKey ? 1 : 0) + (altKey ? 2 : 0) + (ctrlKey ? 4 : 0);
	if (mod === 1) return null;

	let code: number;
	switch (key) {
		case "Enter":
			code = KEY_ENTER;
			break;
		case "Tab":
			if (mod === 2) return null;
			code = KEY_TAB;
			break;
		case "Backspace":
			if (level < 2 || mod === 5) return null;
			code = 8; // xterm reports the BackSpace keysym as 8, not DEL
			break;
		case "Escape":
			if (level < 2 && !altKey) return null;
			code = KEY_ESCAPE;
			break;
		default:
			return null;
	}
	return `\x1b[27;${mod};${code}~`;
}

/**
 * The one key-encoding mode lookup for modified keys. Kitty flags take
 * precedence: a program that pushed Kitty flags gets Kitty encoding whatever
 * modifyOtherKeys level is also set. Returns null when the legacy encoding
 * applies.
 */
export function modifiedKeySequence(
	e: Pick<KeyboardEvent, "key" | "shiftKey" | "altKey" | "ctrlKey" | "metaKey">,
	modes: { kittyFlags: number; modifyOtherKeys: number },
): string | null {
	if (modes.kittyFlags & 1) return kittySequenceForKey(e.key, e.shiftKey, e.altKey, e.ctrlKey, e.metaKey);
	return modifyOtherKeysSequence(e.key, e.shiftKey, e.altKey, e.ctrlKey, e.metaKey, modes.modifyOtherKeys);
}
