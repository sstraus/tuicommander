import { fireEvent, render, screen } from "@solidjs/testing-library";
import { expect, it, vi } from "vitest";
import { NeutralGraphEditor } from "./NeutralGraphEditor";
import type { NeutralDefinition } from "./neutralClient";

// Catches: switching to a scope keeps a detached viewport in ResizeObserver until graph view is restored.
it("stops observing the detached canvas while scope view is open", () => {
	const observed = new Set<Element>();
	vi.stubGlobal(
		"ResizeObserver",
		class {
			observe(target: Element) {
				observed.add(target);
			}
			unobserve(target: Element) {
				observed.delete(target);
			}
			disconnect() {
				observed.clear();
			}
		},
	);
	const definition: NeutralDefinition = {
		control: {
			nodes: { start: { type: "start" }, branch: { type: "fork", scope: "scope" } },
			edges: { start: { next: "branch" } },
		},
		inputs: { fields: {} },
		outputs: { fields: {} },
		outcomes: [],
		subject: null,
		instances: [],
		input_bindings: {},
		conditions: {},
		collections: {},
		loops: {},
		forks: { scope: { branches: {} } },
		output_bindings: {},
		subflows: [],
	};
	try {
		render(() => (
			<NeutralGraphEditor
				definition={definition}
				selected="branch"
				activities={[]}
				labels={{}}
				onInspectBody={() => {}}
				onSelect={() => {}}
				onChange={() => {}}
			/>
		));
		const canvas = screen.getByLabelText("Scrollable workflow canvas");
		expect(observed.has(canvas)).toBe(true);
		fireEvent.click(screen.getByRole("button", { name: /Open scope/ }));
		expect(canvas.isConnected).toBe(false);
		expect(observed.has(canvas)).toBe(false);
		fireEvent.click(screen.getByRole("button", { name: "Workflow graph" }));
		expect(observed.has(screen.getByLabelText("Scrollable workflow canvas"))).toBe(true);
	} finally {
		vi.unstubAllGlobals();
	}
});
