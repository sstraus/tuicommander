import { fireEvent, render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";
import type { RunProgress } from "../../components/WorkflowDesigner/neutralInspectionTypes";
import { RunGraph } from "../../components/WorkflowDesigner/RunGraph";

const progress: RunProgress = {
	name: "Plan an issue",
	node_states: { start: "completed", decide: "current" },
	waiting_on_approval: false,
	approvals: [],
	started_ms: 0,
	updated_ms: 0,
	publication: {
		format_version: 1,
		project: "/repo",
		id: "plan",
		revision: 1,
		editor: { labels: { decide: "Does the supplied issue have enough detail to start planning?" }, presets: {} },
		pins: { pins: [] },
		subflow_pins: [],
		definition: {
			control: {
				nodes: {
					start: { type: "start" },
					decide: { type: "condition", condition: "ready" },
					done: { type: "end", outcome: "done" },
				},
				edges: { start: { next: "decide" }, decide: { true: "done" } },
			},
			inputs: { fields: {} },
			outputs: { fields: {} },
			outcomes: ["done"],
			subject: null,
			instances: [],
			input_bindings: {},
			conditions: {},
			collections: {},
			loops: {},
			forks: {},
			output_bindings: {},
			subflows: [],
		},
	},
};

describe("RunGraph", () => {
	it("opens at full size and lets the reader enter and leave the fitted overview", () => {
		const { getByRole } = render(() => <RunGraph progress={progress} />);
		const fit = getByRole("button", { name: "Fit to view" });
		const graph = getByRole("region", { name: "Scrollable run graph" });
		expect(fit).toHaveAttribute("aria-pressed", "false");
		expect(graph).toHaveAttribute("tabindex", "0");
		expect(screen.getByText(/100%/)).toBeVisible();
		fireEvent.click(fit);
		expect(fit).toHaveAttribute("aria-pressed", "true");
		expect(screen.getByText("Overview")).toBeVisible();
		fireEvent.click(fit);
		expect(screen.getByText(/100%/)).toBeVisible();
	});

	it("zooms the SVG with the wheel and resets to full size after Fit to view", () => {
		render(() => <RunGraph progress={progress} />);
		const graph = screen.getByRole("region", { name: "Scrollable run graph" });
		const image = screen.getByRole("img", { name: "Live run node states" });
		const fullWidth = Number(image.getAttribute("width"));
		fireEvent.wheel(graph, { deltaY: -120 });
		expect(Number(image.getAttribute("width"))).toBeGreaterThan(fullWidth);
		fireEvent.wheel(graph, { deltaY: -1_000_000 });
		expect(Number(image.getAttribute("width"))).toBe(fullWidth * 4);
		const fit = screen.getByRole("button", { name: "Fit to view" });
		fireEvent.click(fit);
		fireEvent.click(fit);
		expect(Number(image.getAttribute("width"))).toBe(fullWidth);
	});

	it("pans with a mouse or one finger and zooms with two fingers", () => {
		render(() => <RunGraph progress={progress} />);
		const graph = screen.getByRole("region", { name: "Scrollable run graph" });
		const image = screen.getByRole("img", { name: "Live run node states" });
		const fullWidth = Number(image.getAttribute("width"));
		// The test DOM has no layout; give pointer hit testing a viewport.
		Object.defineProperties(graph, { clientWidth: { value: 300 }, clientHeight: { value: 200 } });
		const pointer = (type: string, id: number, x: number, y: number, pointerType: string) => {
			const event = new MouseEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y });
			Object.defineProperties(event, { pointerId: { value: id }, pointerType: { value: pointerType } });
			fireEvent(graph, event);
		};
		pointer("pointerdown", 1, 60, 80, "mouse");
		pointer("pointermove", 1, 30, 40, "mouse");
		expect([graph.scrollLeft, graph.scrollTop]).toEqual([30, 40]);
		pointer("pointerup", 1, 30, 40, "mouse");
		pointer("pointerdown", 2, 60, 80, "touch");
		pointer("pointermove", 2, 50, 60, "touch");
		expect([graph.scrollLeft, graph.scrollTop]).toEqual([40, 60]);
		pointer("pointerdown", 3, 100, 60, "touch");
		pointer("pointermove", 3, 150, 60, "touch");
		expect(Number(image.getAttribute("width"))).toBe(fullWidth * 2);
		pointer("pointercancel", 3, 150, 60, "touch");
		const before = graph.scrollTop;
		pointer("pointermove", 2, 50, 50, "touch");
		expect(graph.scrollTop).toBe(before + 10);
	});

	it("keeps the full pinned step name available and distinguishes unvisited routes", () => {
		render(() => <RunGraph progress={progress} />);
		const label = progress.publication.editor.labels.decide;
		expect(screen.getByText(label)).toBeVisible();
		expect(screen.getByText(`${label} · current`)).toBeInTheDocument();
		expect(screen.getByText("next").closest("g")).toHaveAttribute("data-unvisited", "false");
		expect(screen.getByText("true").closest("g")).toHaveAttribute("data-unvisited", "true");
	});
});
