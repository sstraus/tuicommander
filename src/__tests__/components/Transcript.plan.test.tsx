// @vitest-environment jsdom
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import { acpTranscript } from "../../stores/acpTranscript";
import type { AcpStreamFrame } from "../../types/acp";
// DEFERRED (2026-11-29) — this recording is a v1 `plan` frame, which the v2
// client ignores; Step 11 (3237) re-records it from ego over v2.
import emptyPlan from "../fixtures/ego-empty-plan-2558.json";

let sequence = 0;
function update(body: Record<string, unknown>) {
	acpTranscript.applyFrame({
		kind: "event",
		connectionId: "plan-connection",
		sessionId: "plan-session",
		generation: 1,
		sequence: ++sequence,
		turnId: null,
		event: { kind: "sessionUpdate", update: body },
	} as AcpStreamFrame);
}
function mount() {
	return render(() => (
		<Transcript
			entries={() => acpTranscript.entries("plan-session")}
			busy={() => false}
			emptyMessage="Empty"
			observeToolDuration={false}
		/>
	));
}
beforeEach(() => {
	acpTranscript.reset();
	sequence = 0;
});
afterEach(cleanup);
/** A v2 plan snapshot: the whole `items` plan for one planId. */
function plan(entries: Record<string, unknown>[]) {
	return { sessionUpdate: "plan_update", plan: { type: "items", planId: "worklist", entries } };
}
describe("ACP plan snapshots at the transcript boundary", () => {
	it("renders no card for the recorded new-session empty plan — catches blank Plan cards on every new turn", () => {
		update(emptyPlan);
		const view = mount();
		expect(view.queryByText("Plan")).toBeNull();
	});
	it("clears old steps when the full plan becomes empty — catches a stale plan surviving a reset", () => {
		update(plan([{ content: "Inspect the queue", status: "pending", priority: "high" }]));
		const view = mount();
		expect(view.getByText("Inspect the queue")).toBeTruthy();
		update(plan([]));
		expect(view.queryByText("Plan")).toBeNull();
		expect(view.queryByText("Inspect the queue")).toBeNull();
	});
	it("renders steps after an empty snapshot — catches suppressing later nonempty plans", () => {
		update(plan([]));
		const view = mount();
		update(plan([{ content: "Verify the result", status: "in_progress", priority: "high" }]));
		expect(view.getByText("Plan")).toBeTruthy();
		expect(view.getByText("Verify the result")).toBeTruthy();
	});
});
