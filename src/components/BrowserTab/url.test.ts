import { describe, expect, it } from "vitest";
import { addressOf } from "./url";

describe("addressOf", () => {
	// Catches: a domain typed without a scheme not being recognised, or local hosts sent to https.
	it("turns addresses with or without a scheme into URLs", () => {
		expect(addressOf("google.com")).toBe("https://google.com");
		expect(addressOf(" github.com/sstraus/tuicommander ")).toBe("https://github.com/sstraus/tuicommander");
		expect(addressOf("docs.rs:443/tokio")).toBe("https://docs.rs:443/tokio");
		expect(addressOf("https://example.com/a?b=1")).toBe("https://example.com/a?b=1");
		expect(addressOf("http://intranet")).toBe("http://intranet");
		expect(addressOf("localhost:5173")).toBe("http://localhost:5173");
		expect(addressOf("127.0.0.1:8080/x")).toBe("http://127.0.0.1:8080/x");
	});

	// Catches: palette commands and search words hijacked by a Browser entry.
	it("rejects commands, words and other schemes", () => {
		for (const text of [
			"",
			"zoom in",
			"toggle",
			"google",
			"open google.com",
			"file:///etc/hosts",
			"v1.2",
			"https://",
		]) {
			expect(addressOf(text), text).toBeNull();
		}
	});
});
