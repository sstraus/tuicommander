import { readFileSync } from "node:fs";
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

// Catches: a prompt composer bypasses the shared keyboard model.
it.each([
	"src/components/ComposePanel/ComposePanel.tsx",
	"src/components/AIChatPanel/Composer.tsx",
	"src/mobile/components/CommandInput.tsx",
])("%s uses the shared keybinding owner", (path) => {
	const source = readFileSync(path, "utf8");
	expect(source, path).toContain("promptKeyAction");
	expect(source, path).toMatch(/import \{ promptKeyAction \} from/);
});
