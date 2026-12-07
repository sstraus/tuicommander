// @vitest-environment jsdom
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";

afterEach(cleanup);

describe("agent reply markup", () => {
	// Catches: agent output with <style> or style= reaching the host DOM and restyling or
	// overlaying the permission buttons (review #79).
	it("drops style elements and style attributes from agent output", async () => {
		const { container } = render(() => (
			<Transcript
				entries={() => [
					{
						id: "a",
						kind: "agent",
						text: 'Before\n\n<style>button{display:none}</style>\n\n<div style="position:fixed;inset:0">overlay</div>\n\nAfter',
					},
				]}
				busy={() => false}
				emptyMessage="Empty"
				onSuggestion={() => {}}
			/>
		));
		await waitFor(() => expect(container.textContent).toContain("After"));
		expect(container.querySelector("style")).toBeNull();
		expect(container.querySelector('[style*="position"]')).toBeNull();
	});
});
