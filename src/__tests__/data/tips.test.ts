import { describe, expect, it } from "vitest";
import { TIPS } from "../../data/tips";

describe("tips", () => {
	// The protocol is always on (`kitty_keyboard: true` in the terminal grid) and
	// an agent turns it on by requesting it. No Settings page has ever had a
	// toggle for it, so a tip that sends the user looking for one is wrong.
	it("does not send the user to Settings for the Kitty keyboard protocol", () => {
		const kitty = TIPS.find((tip) => tip.feature === "Kitty Keyboard Protocol");
		expect(kitty).toBeDefined();
		expect(kitty?.description).not.toMatch(/Settings/);
	});
});
