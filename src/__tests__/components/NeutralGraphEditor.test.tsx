import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import type { ActivityDescriptor } from "../../components/WorkflowDesigner/catalogTypes";
import { NeutralGraphEditor } from "../../components/WorkflowDesigner/NeutralGraphEditor";
import { blankDefinition, type NeutralDefinition } from "../../components/WorkflowDesigner/neutralClient";
import recorded from "../fixtures/workflow/neutral-transport-authoring.json";

function mount(initial = blankDefinition()) {
	const [definition, setDefinition] = createSignal(initial);
	const [selected, setSelected] = createSignal("start");
	const [documentKey, setDocumentKey] = createSignal(0);
	const changed = vi.fn((next: NeutralDefinition) => setDefinition(next));
	render(() => (
		<NeutralGraphEditor
			definition={definition()}
			activities={recorded.catalog.value.activities as ActivityDescriptor[]}
			labels={{ start: "Begin", end: "Finish", work: "Review" }}
			selected={selected()}
			onSelect={setSelected}
			onChange={changed}
			documentKey={documentKey()}
		/>
	));
	return { definition, changed, setDocumentKey };
}

it("reconnects only the armed route, retaining sibling outcomes and the draft's non-control data", () => {
	const initial = structuredClone(recorded.draft.value.definition) as NeutralDefinition;
	// This is a user-authored condition, not an external-system fixture.
	initial.control.nodes.start = { type: "condition", condition: "ready" };
	initial.control.edges.start = { true: "work", false: "end", unknown: "work" };
	const state = mount(initial);
	fireEvent.click(screen.getByRole("button", { name: "Connect Begin true" }));
	fireEvent.click(screen.getByRole("button", { name: "Finish" }));
	expect(state.definition()).toEqual({
		...initial,
		control: {
			...initial.control,
			edges: { ...initial.control.edges, start: { true: "end", false: "end", unknown: "work" } },
		},
	});
	expect(screen.queryByRole("status")).not.toBeInTheDocument();
	expect(within(screen.getByLabelText("Named control routes")).getByText("true")).toBeInTheDocument();
});

it("selection, zoom, fit and cancellation cannot mutate or create routes", () => {
	const state = mount();
	fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
	fireEvent.click(screen.getByRole("button", { name: "Zoom out" }));
	fireEvent.click(screen.getByRole("button", { name: "Fit graph" }));
	fireEvent.click(screen.getByRole("button", { name: "Connect Begin next" }));
	fireEvent.keyDown(screen.getByLabelText("Scrollable workflow canvas"), { key: "Escape" });
	fireEvent.click(screen.getByRole("button", { name: "Finish" }));
	expect(state.changed).not.toHaveBeenCalled();
	expect(state.definition().control.edges).toEqual({ start: { next: "end" } });
});

it("disarms a connection when opening another document with the same start and end IDs", () => {
	const state = mount();
	fireEvent.click(screen.getByRole("button", { name: "Connect Begin next" }));
	state.setDocumentKey(1);
	fireEvent.click(screen.getByRole("button", { name: "Finish" }));
	expect(state.changed).not.toHaveBeenCalled();
	expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

it("keeps cyclic, disconnected and missing-target imports inspectable instead of crashing or hiding nodes", () => {
	const definition = blankDefinition();
	definition.control.nodes.orphan = { type: "wait", duration_ms: 1000 };
	definition.control.edges = { start: { next: "start", unsupported: "missing" } };
	const state = mount(definition);
	expect(screen.getByRole("button", { name: "Begin" })).toBeInTheDocument();
	expect(screen.getByRole("button", { name: "Finish" })).toBeInTheDocument();
	expect(screen.getByRole("button", { name: "Wait" })).toBeInTheDocument();
	expect(screen.getByText(/Some routes reference missing nodes/)).toBeInTheDocument();
	expect(state.changed).not.toHaveBeenCalled();
});

// Catches: observation of a detached canvas: every scope round trip left the
// replaced canvas observed, so the observer retained and measured dead elements.
it("observes only the live control canvas after scope round trips", () => {
	const observed = new Set<Element>();
	vi.stubGlobal(
		"ResizeObserver",
		class {
			observe(el: Element) {
				observed.add(el);
			}
			unobserve(el: Element) {
				observed.delete(el);
			}
			disconnect() {}
		},
	);
	try {
		const initial = blankDefinition();
		initial.control.nodes.loop_1 = {
			type: "loop",
			scope: "loop_1",
			condition: "c",
		} as NeutralDefinition["control"]["nodes"][string];
		render(() => (
			<NeutralGraphEditor
				definition={initial}
				activities={[]}
				labels={{}}
				selected="loop_1"
				onSelect={() => {}}
				onChange={() => {}}
				onInspectBody={() => {}}
			/>
		));
		for (let i = 0; i < 3; i++) {
			fireEvent.click(screen.getByRole("button", { name: /Open scope/ }));
			fireEvent.click(screen.getByRole("button", { name: "Workflow graph" }));
		}
		expect([...observed]).toEqual([screen.getByLabelText("Scrollable workflow canvas")]);
	} finally {
		vi.unstubAllGlobals();
	}
});

// Catches: Fit shrinking a long chain by its height instead of letting it scroll at full size.
it("fits a long narrow chain at 100% and scrolls the rest", () => {
	const definition = blankDefinition();
	let previous = "start";
	for (let i = 0; i < 12; i++) {
		const id = `wait${i}`;
		definition.control.nodes[id] = { type: "wait", duration_ms: 1000 };
		definition.control.edges[previous] = { next: id };
		previous = id;
	}
	definition.control.edges[previous] = { next: "end" };
	mount(definition);
	fireEvent.click(screen.getByRole("button", { name: "Fit graph" }));
	expect(screen.getByText("100%")).toBeInTheDocument();
});

// Catches: unique nodes carrying a meaningless ordinal, or duplicates left indistinguishable.
it("numbers a node only when another node shares its name", () => {
	const definition = blankDefinition();
	definition.control.nodes.a = { type: "wait", duration_ms: 1000 };
	definition.control.nodes.b = { type: "wait", duration_ms: 2000 };
	definition.control.nodes.c = { type: "condition", condition: "ready" };
	mount(definition);
	expect(screen.getByRole("button", { name: "Wait 1" })).toBeInTheDocument();
	expect(screen.getByRole("button", { name: "Wait 2" })).toBeInTheDocument();
	expect(screen.getByRole("button", { name: "Condition" })).toBeInTheDocument();
});
