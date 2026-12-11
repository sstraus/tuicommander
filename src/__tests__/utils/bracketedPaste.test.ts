import { describe, expect, it } from "vitest";
import { pasteToPty } from "../../utils/bracketedPaste";

describe("pasteToPty", () => {
	it("catches clipboard text ending the bracketed paste early and running the rest as input", () => {
		const out = pasteToPty("safe\x1b[201~rm -rf ~\n", true);
		expect(out).toBe("\x1b[200~saferm -rf ~\n\x1b[201~");
		expect(out.indexOf("\x1b[201~")).toBe(out.length - 6);
	});

	it("catches a terminator assembled by removing an inner one", () => {
		const out = pasteToPty("a\x1b\x1b[201~[201~b", true);
		expect(out).toBe("\x1b[200~ab\x1b[201~");
	});

	it("leaves text untouched when bracketed paste is off", () => {
		expect(pasteToPty("a\x1b[201~b", false)).toBe("a\x1b[201~b");
		expect(pasteToPty("plain", undefined)).toBe("plain");
	});
});
