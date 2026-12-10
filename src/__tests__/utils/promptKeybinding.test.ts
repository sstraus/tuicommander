import { describe, expect, it } from "vitest";
import { promptKeyAction } from "../../utils/promptKeybinding";

describe("prompt keyboard model", () => {
	// Catches: IME confirmation or an unrelated shortcut being treated as send/park.
	it.each([{ key: "Enter", isComposing: true }, { key: "s", ctrlKey: true, altKey: true }, { key: "s" }])(
		"ignores unrelated/composing keys %o",
		(init) => {
			expect(promptKeyAction(new KeyboardEvent("keydown", init))).toBeNull();
		},
	);
});
