import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "./browserClient";
import { DesignPanel } from "./DesignPanel";

vi.mock("./browserClient", async (orig) => ({
	...(await orig<typeof import("./browserClient")>()),
	browserDesign: vi.fn(),
	browserDesignAgents: vi.fn(),
}));

const card = { id: "c1", tag: "button", selector: "#save", url: "http://localhost:5173/", comment: "" };
afterEach(() => vi.clearAllMocks());

describe("DesignPanel", () => {
	// Catches: Send reaching the wrong agent, or sending with no recipient chosen from the repository's agents.
	it("sends the cards to the selected agent of the repository", async () => {
		vi.mocked(client.browserDesignAgents).mockResolvedValue({
			agents: [
				{ sessionId: "s1", label: "Claude" },
				{ sessionId: "s2", label: "Codex" },
			],
		});
		vi.mocked(client.browserDesign).mockResolvedValue({ armed: false, cards: [] });
		const onView = vi.fn();
		render(() => <DesignPanel tabId="7" view={{ armed: false, cards: [card] }} onView={onView} />);
		const select = (await screen.findByLabelText("Send to")) as HTMLSelectElement;
		await waitFor(() => expect(select.value).toBe("s1"));
		fireEvent.change(select, { target: { value: "s2" } });
		fireEvent.click(screen.getByText("Send to agent"));
		await waitFor(() => expect(client.browserDesign).toHaveBeenCalledWith("7", { op: "send", sessionId: "s2" }));
		await waitFor(() => expect(onView).toHaveBeenCalledWith({ armed: false, cards: [] }));
	});

	// Catches: a comment typed in a card never reaching the backend that owns it, and a refused send going unseen.
	it("stores a comment per card and shows a refused send", async () => {
		vi.mocked(client.browserDesignAgents).mockResolvedValue({ agents: [{ sessionId: "s1", label: "Claude" }] });
		vi.mocked(client.browserDesign).mockRejectedValue("Each sent pick needs a comment");
		render(() => <DesignPanel tabId="7" view={{ armed: false, cards: [card] }} onView={() => {}} />);
		fireEvent.change(screen.getByLabelText("What should change?"), { target: { value: "Larger" } });
		await waitFor(() =>
			expect(client.browserDesign).toHaveBeenCalledWith("7", { op: "comment", id: "c1", comment: "Larger" }),
		);
		expect((await screen.findByRole("alert")).textContent).toContain("Each sent pick needs a comment");
	});

	// Catches: an empty panel giving no hint how to start a pick.
	it("tells the user how to pick when there are no cards", () => {
		render(() => <DesignPanel tabId="7" view={{ armed: false, cards: [] }} onView={() => {}} />);
		expect(screen.getByText("Click Pick, then click an element on the page.")).toBeTruthy();
	});
});
