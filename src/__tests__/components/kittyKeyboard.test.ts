import { describe, expect, it } from "vitest";
import { kittySequenceForKey, modifyOtherKeysSequence } from "../../components/Terminal/kittyKeyboard";

describe("kittySequenceForKey", () => {
	// Plain keys without modifiers — should return null (legacy encoding)
	it("plain Enter returns null", () => {
		expect(kittySequenceForKey("Enter", false, false, false, false)).toBeNull();
	});

	it("plain Tab returns null", () => {
		expect(kittySequenceForKey("Tab", false, false, false, false)).toBeNull();
	});

	it("plain Backspace returns null", () => {
		expect(kittySequenceForKey("Backspace", false, false, false, false)).toBeNull();
	});

	// Escape is always encoded in kitty mode (even without modifiers)
	it("plain Escape returns CSI 27 u", () => {
		expect(kittySequenceForKey("Escape", false, false, false, false)).toBe("\x1b[27u");
	});

	// Modified Enter
	it("Shift+Enter returns CSI 13;2u", () => {
		expect(kittySequenceForKey("Enter", true, false, false, false)).toBe("\x1b[13;2u");
	});

	it("Ctrl+Enter returns CSI 13;5u", () => {
		expect(kittySequenceForKey("Enter", false, false, true, false)).toBe("\x1b[13;5u");
	});

	it("Ctrl+Shift+Enter returns CSI 13;6u", () => {
		expect(kittySequenceForKey("Enter", true, false, true, false)).toBe("\x1b[13;6u");
	});

	it("Alt+Enter returns CSI 13;3u", () => {
		expect(kittySequenceForKey("Enter", false, true, false, false)).toBe("\x1b[13;3u");
	});

	// Modified Escape
	it("Shift+Escape returns CSI 27;2u", () => {
		expect(kittySequenceForKey("Escape", true, false, false, false)).toBe("\x1b[27;2u");
	});

	// Modified Tab
	it("Shift+Tab returns CSI 9;2u", () => {
		expect(kittySequenceForKey("Tab", true, false, false, false)).toBe("\x1b[9;2u");
	});

	// Modified Backspace
	it("Ctrl+Backspace returns CSI 127;5u", () => {
		expect(kittySequenceForKey("Backspace", false, false, true, false)).toBe("\x1b[127;5u");
	});

	it("Shift+Backspace returns CSI 127;2u", () => {
		expect(kittySequenceForKey("Backspace", true, false, false, false)).toBe("\x1b[127;2u");
	});

	// Meta key (macOS Cmd) — always returns null (pass through to OS)
	it("Meta+Enter returns null", () => {
		expect(kittySequenceForKey("Enter", false, false, false, true)).toBeNull();
	});

	it("Meta+Escape returns null", () => {
		expect(kittySequenceForKey("Escape", false, false, false, true)).toBeNull();
	});

	// Unknown/unhandled keys return null
	it("regular letter 'a' returns null", () => {
		expect(kittySequenceForKey("a", false, false, false, false)).toBeNull();
	});

	it("Shift+A returns null", () => {
		expect(kittySequenceForKey("A", true, false, false, false)).toBeNull();
	});

	it("Ctrl+C returns null", () => {
		expect(kittySequenceForKey("c", false, false, true, false)).toBeNull();
	});

	it("F1 returns null", () => {
		expect(kittySequenceForKey("F1", false, false, false, false)).toBeNull();
	});

	// Combined modifier math: shift(1) + alt(2) + ctrl(4) = 7, encoded as 8 (7+1)
	it("Ctrl+Alt+Shift+Enter returns CSI 13;8u", () => {
		expect(kittySequenceForKey("Enter", true, true, true, false)).toBe("\x1b[13;8u");
	});
});

// Expected values from xterm's table (vte doc/modifyOtherKeys-example.txt),
// rewritten in the formatOtherKeys=0 form CSI 27 ; mod ; code ~.
describe("modifyOtherKeysSequence", () => {
	const seq = (key: string, mods: { s?: boolean; a?: boolean; c?: boolean; m?: boolean }, level: number) =>
		modifyOtherKeysSequence(key, !!mods.s, !!mods.a, !!mods.c, !!mods.m, level);

	// Catches: Ctrl+Enter / Shift+Enter collapsing to CR for a program that asked for modifyOtherKeys.
	it("reports modified Enter at levels 1 and 2", () => {
		for (const level of [1, 2]) {
			expect(seq("Enter", { c: true }, level)).toBe("\x1b[27;5;13~");
			expect(seq("Enter", { s: true }, level)).toBe("\x1b[27;2;13~");
			expect(seq("Enter", { s: true, a: true, c: true }, level)).toBe("\x1b[27;8;13~");
		}
	});

	// Catches: escape sequences sent without negotiation, for unmodified keys, or for Cmd.
	it("returns null at level 0, for unmodified keys and for Meta", () => {
		expect(seq("Enter", { c: true }, 0)).toBeNull();
		expect(seq("Enter", {}, 2)).toBeNull();
		expect(seq("Escape", {}, 2)).toBeNull();
		expect(seq("Enter", { c: true, m: true }, 2)).toBeNull();
		expect(seq("a", { c: true }, 2)).toBeNull();
	});

	// Catches: level 1 reporting the keys xterm leaves to their legacy meaning.
	it("keeps well-known keys legacy at level 1 and reports them at level 2", () => {
		expect(seq("Backspace", { s: true }, 1)).toBeNull();
		expect(seq("Backspace", { s: true }, 2)).toBe("\x1b[27;2;8~");
		expect(seq("Backspace", { c: true }, 2)).toBeNull();
		expect(seq("Escape", { c: true }, 1)).toBeNull();
		expect(seq("Escape", { a: true }, 1)).toBe("\x1b[27;3;27~");
		expect(seq("Escape", { c: true }, 2)).toBe("\x1b[27;5;27~");
		expect(seq("Tab", { c: true }, 1)).toBe("\x1b[27;5;9~");
		expect(seq("Tab", { s: true }, 2)).toBeNull();
	});
});
