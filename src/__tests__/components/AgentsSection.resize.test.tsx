import { fireEvent, render, screen } from "@solidjs/testing-library";
import { expect, it, vi } from "vitest";
import { AgentsSection } from "../../components/Sidebar/AgentsSection";
import { agentsSection } from "../../stores/agentsSection";
import { terminalsStore } from "../../stores/terminals";
import { makeTerminal } from "../helpers/store";

// Catches a document mousemove listener that writes the sidebar height after unmount.
it("stops writing the Agents section height when it unmounts mid-drag", () => {
	const previous = { collapsed: agentsSection.collapsed(), height: agentsSection.height() };
	vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
	const agent = terminalsStore.add(makeTerminal({ name: "resize-agent", agentType: "claude" }));
	agentsSection.setCollapsed(false);
	const view = render(() => (
		<div data-testid="sidebar">
			<AgentsSection onShowPrDetail={() => {}} />
		</div>
	));
	try {
		Object.defineProperty(screen.getByTestId("sidebar"), "clientHeight", { value: 1000 });
		const scroller = screen.getByTestId("agents-active");
		const bounds = vi.spyOn(scroller, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 200, 200));
		const divider = screen.getByTestId("agents-section-divider");
		fireEvent.mouseDown(divider, { clientY: 100 });
		fireEvent.mouseMove(document, { clientY: 130 });
		expect(agentsSection.height()).toBe(230);
		fireEvent.mouseUp(document);
		fireEvent.mouseMove(document, { clientY: 150 });
		expect(agentsSection.height()).toBe(230);

		fireEvent.mouseDown(divider, { clientY: 100 });
		fireEvent.mouseMove(document, { clientY: 140 });
		expect(agentsSection.height()).toBe(240);
		bounds.mockRestore();
		view.unmount();
		fireEvent.mouseMove(document, { clientY: 170 });
		expect(agentsSection.height()).toBe(240);
	} finally {
		fireEvent.mouseUp(document);
		view.unmount();
		terminalsStore.remove(agent);
		agentsSection.setCollapsed(previous.collapsed);
		agentsSection.setHeight(previous.height);
		vi.useRealTimers();
	}
});
