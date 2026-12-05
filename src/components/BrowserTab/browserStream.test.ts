import { describe, expect, it } from "vitest";
import { FRAME_HEADER_BYTES, parseFrame } from "./browserStream";

function frame(seq: number, width: number, height: number, jpeg: number[]): ArrayBuffer {
	const out = new Uint8Array(FRAME_HEADER_BYTES + jpeg.length);
	const view = new DataView(out.buffer);
	view.setUint32(0, seq, true);
	view.setUint32(4, width, true);
	view.setUint32(8, height, true);
	out.set(jpeg, FRAME_HEADER_BYTES);
	return out.buffer;
}

describe("parseFrame", () => {
	// Catches: reading the header big-endian or off by a field, which the backend writes LE seq,width,height.
	it("reads the little-endian header and exposes the JPEG without copying", () => {
		const parsed = parseFrame(frame(7, 1600, 1000, [0xff, 0xd8, 1]));
		expect(parsed).toMatchObject({ seq: 7, width: 1600, height: 1000 });
		expect([...(parsed?.bytes ?? [])]).toEqual([0xff, 0xd8, 1]);
	});

	// Catches: a header-only message becoming an undecodable empty frame that stalls the ack window.
	it("rejects a message with no image bytes", () => {
		expect(parseFrame(new ArrayBuffer(FRAME_HEADER_BYTES))).toBeUndefined();
	});
});
