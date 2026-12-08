import { describe, expect, it } from "vitest";

import { decodeBinaryFrame } from "../canvasTerminalUtils";

/**
 * Key-encoding modes in the frame header: the cursor byte (offset 6) carries
 * visibility in bit0 and DECCKM in bit1; keyboard_flags (offset 16) carries the
 * modifyOtherKeys level in bits 6-7 next to the Kitty flags and the alt bit.
 */
function header(cursorFlags: number, keyboardFlags: number): ArrayBuffer {
	const buf = new ArrayBuffer(26);
	const view = new DataView(buf);
	view.setUint8(6, cursorFlags);
	view.setUint8(16, keyboardFlags);
	view.setUint16(18, 24, true); // num_lines
	view.setUint16(20, 80, true); // num_cols
	return buf;
}

describe("decodeBinaryFrame — key-encoding modes", () => {
	// Catches: reading the cursor byte as `!== 0`, which paints a hidden cursor under DECCKM.
	it("keeps cursor visibility and DECCKM independent", () => {
		const hiddenApp = decodeBinaryFrame(header(0x02, 0));
		expect(hiddenApp?.cursorVisible).toBe(false);
		expect(hiddenApp?.appCursorKeys).toBe(true);
		const visibleNormal = decodeBinaryFrame(header(0x01, 0));
		expect(visibleNormal?.cursorVisible).toBe(true);
		expect(visibleNormal?.appCursorKeys).toBe(false);
	});

	// Catches: the level leaking into the Kitty flags or the alt-screen bit, or the reverse.
	it("reads the modifyOtherKeys level apart from the Kitty flags and alt bit", () => {
		const frame = decodeBinaryFrame(header(1, (2 << 6) | 0x20 | 0x05));
		expect(frame?.modifyOtherKeys).toBe(2);
		expect(frame?.keyboardFlags).toBe(0x05);
		expect(frame?.altScreen).toBe(true);
		expect(decodeBinaryFrame(header(1, 1 << 6))?.modifyOtherKeys).toBe(1);
		expect(decodeBinaryFrame(header(1, 0x3f))?.modifyOtherKeys).toBe(0);
	});
});
